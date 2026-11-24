//! The PDF object writer: indirect objects, object streams and the
//! cross-reference stream (PDF 1.5, SPEC §8).
//!
//! Streams are compressed with zlib-format Flate (`miniz_oxide`). Compression is the
//! writer's largest cost, and each stream is independent: once a document has queued
//! [`PAR_MIN_BYTES`] of stream data, [`Objects::add_stream`] hands every stream to a
//! pool of worker threads ([`Pool`]) and the writer goes on (laying out the next page's
//! content) while they compress. The output does not depend on the threads: every
//! stream is compressed alone, and the objects are kept by number.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};

/// Below this much stream data a document's streams are compressed on the calling
/// thread: for a short document, worker threads (and their allocator arenas) cost
/// more than they save.
const PAR_MIN_BYTES: usize = 256 << 10;
/// At most this many compression workers (each holds a deflate state of its own).
const MAX_WORKERS: usize = 8;

/// zlib-compresses each item (`data` of it), on worker threads when there is enough.
fn compress_all<T: Sync>(
    items: &[T],
    level: i32,
    data: impl Fn(&T) -> &[u8] + Sync,
) -> Vec<Vec<u8>> {
    let total: usize = items.iter().map(|i| data(i).len()).sum();
    if total < PAR_MIN_BYTES {
        items
            .iter()
            .map(|i| zlib_compress(data(i), level))
            .collect()
    } else {
        par_map(items, |i| zlib_compress(data(i), level))
    }
}

/// A stream to compress: object number, dictionary entries, data.
type Job = (i32, String, Vec<u8>);

/// Worker threads compressing streams in the background (see the module docs).
struct Pool {
    jobs: Option<mpsc::Sender<Job>>,
    done: mpsc::Receiver<Job>,
    workers: Vec<std::thread::JoinHandle<()>>,
}

impl std::fmt::Debug for Pool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pool")
            .field("workers", &self.workers.len())
            .finish_non_exhaustive()
    }
}

impl Pool {
    fn new(level: i32) -> Pool {
        let threads = std::thread::available_parallelism()
            .map_or(1, std::num::NonZero::get)
            .saturating_sub(1)
            .clamp(1, MAX_WORKERS);
        let (jobs, rx) = mpsc::channel::<Job>();
        let rx = Arc::new(Mutex::new(rx));
        let (tx, done) = mpsc::channel::<Job>();
        let workers = (0..threads)
            .map(|_| {
                let rx = Arc::clone(&rx);
                let tx = tx.clone();
                std::thread::spawn(move || loop {
                    // keep: the lock is held only while waiting for the next job
                    let job = match rx.lock() {
                        Ok(r) => r.recv(),
                        Err(_) => return,
                    };
                    let Ok((n, dict, data)) = job else { return };
                    let z = zlib_compress(&data, level);
                    if tx.send((n, dict, z)).is_err() {
                        return;
                    }
                })
            })
            .collect();
        Pool {
            jobs: Some(jobs),
            done,
            workers,
        }
    }

    fn send(&self, job: Job) {
        if let Some(j) = &self.jobs {
            // keep: the workers only stop when the sender is dropped (or a worker panicked,
            // which `finish` re-raises)
            let _ = j.send(job);
        }
    }

    /// Waits for the workers; the compressed streams, in no particular order.
    fn finish(mut self) -> Vec<Job> {
        drop(self.jobs.take());
        for w in std::mem::take(&mut self.workers) {
            if let Err(e) = w.join() {
                std::panic::resume_unwind(e);
            }
        }
        self.done.try_iter().collect()
    }
}

/// `f` over `items` on up to `available_parallelism` threads, results in item order.
pub(crate) fn par_map<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let threads = std::thread::available_parallelism()
        .map_or(1, std::num::NonZero::get)
        .min(items.len());
    if threads <= 1 {
        return items.iter().map(f).collect();
    }
    let results: Mutex<Vec<Option<R>>> =
        Mutex::new(std::iter::repeat_with(|| None).take(items.len()).collect());
    let next = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(item) = items.get(i) else { break };
                let r = f(item);
                // keep: a poisoned lock means another worker panicked; that panic
                // propagates out of the scope anyway
                if let Ok(mut v) = results.lock() {
                    v[i] = Some(r);
                }
            });
        }
    });
    results
        .into_inner()
        .unwrap_or_default()
        .into_iter()
        .flatten()
        .collect()
}

/// The most object data in one object stream (unless it holds a single object).
const OBJSTM_BYTES: usize = 64 << 10;

/// A stream at least this long is compressed in strips on worker threads.
const STRIPS_MIN_BYTES: usize = 512 << 10;
/// The bytes of one strip (as the images', `images.rs`).
const STRIP_BYTES: usize = 256 << 10;

/// Deflates `data` into `out` in `format` at `level`, ending with `flush`, with this
/// thread's compressor (its tables are large: one per thread, reset for every stream;
/// the bytes are those of a fresh compressor).
pub(crate) fn deflate(
    data: &[u8],
    format: miniz_oxide::DataFormat,
    level: u8,
    flush: miniz_oxide::deflate::core::TDEFLFlush,
    out: &mut Vec<u8>,
) {
    use miniz_oxide::deflate::core::{compress_to_output, CompressorOxide};
    thread_local! {
        static COMPRESSOR: std::cell::RefCell<Option<Box<CompressorOxide>>> =
            const { std::cell::RefCell::new(None) };
    }
    COMPRESSOR.with(|cell| {
        let mut slot = cell.borrow_mut();
        let c = slot.get_or_insert_with(Box::default);
        c.reset();
        c.set_format_and_level(format, level.clamp(0, 10));
        compress_to_output(c, data, flush, |b| {
            out.extend_from_slice(b);
            true
        });
    });
}

/// zlib-format Flate compression of `data` at `level` (1–9). A stream of at least
/// [`STRIPS_MIN_BYTES`] is compressed in strips of [`STRIP_BYTES`] on worker threads:
/// raw deflate blocks ended by a sync flush, joined into one zlib stream with the
/// combined Adler-32 (SPEC §8), so the bytes do not depend on the number of threads.
pub(crate) fn zlib_compress(data: &[u8], level: i32) -> Vec<u8> {
    use miniz_oxide::deflate::core::TDEFLFlush;
    use miniz_oxide::DataFormat;
    let level = level.clamp(1, 9) as u8;
    if data.len() < STRIPS_MIN_BYTES {
        let mut out = Vec::with_capacity(data.len() / 4 + 64);
        deflate(data, DataFormat::Zlib, level, TDEFLFlush::Finish, &mut out);
        return out;
    }
    let strips: Vec<&[u8]> = data.chunks(STRIP_BYTES).collect();
    let last = strips.len() - 1;
    let indexed: Vec<(usize, &[u8])> = strips.into_iter().enumerate().collect();
    let parts = par_map(&indexed, |&(i, s)| {
        let flush = if i == last {
            TDEFLFlush::Finish
        } else {
            TDEFLFlush::Sync
        };
        let mut z = Vec::with_capacity(s.len() / 4 + 64);
        deflate(s, DataFormat::Raw, level, flush, &mut z);
        (z, crate::images::adler32(s), s.len())
    });
    let mut out = Vec::with_capacity(parts.iter().map(|p| p.0.len()).sum::<usize>() + 6);
    out.extend_from_slice(&[0x78, 0xDA]);
    let mut adler = 1;
    for (z, a, n) in parts {
        out.extend_from_slice(&z);
        adler = crate::images::adler32_combine(adler, a, n);
    }
    out.extend_from_slice(&adler.to_be_bytes());
    out
}

/// One finished object: its body without `N 0 obj`/`endobj`.
#[derive(Debug, Clone)]
struct Obj {
    body: Vec<u8>,
    /// May go into an object stream (not a stream itself).
    compressible: bool,
}

/// Collects objects and assembles the file.
#[derive(Debug)]
pub(crate) struct Objects {
    next: i32,
    objs: BTreeMap<i32, Obj>,
    /// zlib level (0 = no compression).
    pub compress_level: i32,
    /// Put small objects into object streams.
    pub object_streams: bool,
    /// Streams waiting for compression before the [`Pool`] starts.
    pending: Vec<Job>,
    pending_bytes: usize,
    pool: Option<Pool>,
}

impl Objects {
    pub fn new(compress_level: i32, object_streams: bool) -> Objects {
        Objects {
            next: 1,
            objs: BTreeMap::new(),
            compress_level,
            object_streams,
            pending: Vec::new(),
            pending_bytes: 0,
            pool: None,
        }
    }

    pub fn alloc(&mut self) -> i32 {
        let n = self.next;
        self.next += 1;
        n
    }

    /// Adds a complete non-stream object (e.g. `<< /Type /Page ... >>`).
    pub fn add(&mut self, n: i32, body: impl Into<Vec<u8>>) {
        self.objs.insert(
            n,
            Obj {
                body: body.into(),
                compressible: true,
            },
        );
    }

    /// Adds a stream object with dictionary entries `dict` (without `<<>>`
    /// and `/Length`), compressing `data` if compression is on (queued: see the
    /// module documentation).
    pub fn add_stream(&mut self, n: i32, dict: &str, data: &[u8]) {
        if self.compress_level == 0 {
            self.add_encoded_stream(n, dict, data, false);
            return;
        }
        let job = (n, dict.to_string(), data.to_vec());
        if let Some(p) = &self.pool {
            p.send(job);
            return;
        }
        self.pending_bytes += data.len();
        self.pending.push(job);
        if self.pending_bytes >= PAR_MIN_BYTES {
            let pool = Pool::new(self.compress_level);
            for j in self.pending.drain(..) {
                pool.send(j);
            }
            self.pool = Some(pool);
        }
    }

    /// Compresses the queued streams (waits for the pool).
    fn flush(&mut self) {
        let mut done = self.pool.take().map(Pool::finish).unwrap_or_default();
        let pending = std::mem::take(&mut self.pending);
        self.pending_bytes = 0;
        for (n, dict, data) in pending {
            let z = zlib_compress(&data, self.compress_level);
            done.push((n, dict, z));
        }
        for (n, dict, z) in done {
            self.add_encoded_stream(n, &dict, &z, true);
        }
    }

    /// Adds a stream object whose `data` is already encoded (`flate` says
    /// whether `/Filter /FlateDecode` applies), with dictionary entries
    /// `dict` (without `<<>>` and `/Length`).
    pub fn add_encoded_stream(&mut self, n: i32, dict: &str, data: &[u8], flate: bool) {
        let filter = if flate { "/Filter /FlateDecode " } else { "" };
        let mut body = Vec::with_capacity(data.len() + dict.len() + 64);
        body.extend_from_slice(
            format!("<< {dict} {filter}/Length {} >>\nstream\n", data.len()).as_bytes(),
        );
        body.extend_from_slice(data);
        body.extend_from_slice(b"\nendstream\n");
        self.objs.insert(
            n,
            Obj {
                body,
                compressible: false,
            },
        );
    }

    /// Assembles the file: header, objects (small ones in object streams),
    /// cross-reference stream and trailer. The trailer's `/ID` is the MD5 of all
    /// objects ([`digest`]), computed on a second thread while the objects are written.
    pub fn assemble(mut self, root: i32, info: i32) -> Vec<u8> {
        self.flush();
        let objs = std::mem::take(&mut self.objs);
        std::thread::scope(|s| {
            let id = s.spawn(|| digest(&objs));
            let (out, xref) = self.write_objects(&objs);
            let id = id.join().unwrap_or_else(|e| std::panic::resume_unwind(e));
            self.write_xref(out, xref, root, info, id)
        })
    }

    /// The objects, small ones in object streams: the file so far and its
    /// cross-reference entries.
    fn write_objects(&mut self, objs: &BTreeMap<i32, Obj>) -> (Vec<u8>, Xref) {
        let mut out: Vec<u8> = b"%PDF-1.5\n%\xD0\xD4\xC5\xD8\n".to_vec();
        // keep: (type, field2, field3) per object number
        let mut xref: Xref = BTreeMap::new();
        let mut packed: Vec<(i32, &[u8])> = Vec::new();
        for (&n, o) in objs {
            if o.compressible && self.object_streams && self.compress_level > 0 {
                packed.push((n, &o.body));
            } else {
                xref.insert(n, (1, out.len() as u64, 0));
                out.extend_from_slice(format!("{n} 0 obj\n").as_bytes());
                out.extend_from_slice(&o.body);
                if out.last() != Some(&b'\n') {
                    out.push(b'\n');
                }
                out.extend_from_slice(b"endobj\n");
            }
        }
        // keep: object streams of up to 100 objects each, as pdfTeX does, and of up to
        // `OBJSTM_BYTES`, so that a document's many link annotations are compressed in
        // parallel rather than in one long stream
        let mut chunks: Vec<&[(i32, &[u8])]> = Vec::new();
        let (mut start, mut bytes) = (0, 0);
        for (k, (_, body)) in packed.iter().enumerate() {
            if k > start && (k - start == 100 || bytes + body.len() > OBJSTM_BYTES) {
                chunks.push(&packed[start..k]);
                (start, bytes) = (k, 0);
            }
            bytes += body.len() + 1;
        }
        if start < packed.len() {
            chunks.push(&packed[start..]);
        }
        let mut stms = Vec::new();
        for chunk in chunks {
            let stm = self.alloc();
            let mut index = String::new();
            let mut data = Vec::new();
            for (i, (n, body)) in chunk.iter().enumerate() {
                let _ = write!(index, "{} {} ", n, data.len());
                data.extend_from_slice(body);
                data.push(b'\n');
                xref.insert(*n, (2, stm as u64, i as u32));
            }
            index.pop();
            index.push('\n');
            let first = index.len();
            let mut content = index.into_bytes();
            content.extend_from_slice(&data);
            stms.push((stm, chunk.len(), first, content));
        }
        let level = self.compress_level;
        let zs = compress_all(&stms, level, |(_, _, _, content)| content);
        for ((stm, count, first, _), z) in stms.iter().zip(zs) {
            xref.insert(*stm, (1, out.len() as u64, 0));
            out.extend_from_slice(
                format!("{stm} 0 obj\n<< /Type /ObjStm /N {count} /First {first} /Filter /FlateDecode /Length {} >>\nstream\n", z.len())
                    .as_bytes(),
            );
            out.extend_from_slice(&z);
            out.extend_from_slice(b"\nendstream\nendobj\n");
        }
        (out, xref)
    }

    /// The cross-reference stream and the trailer after `out`.
    fn write_xref(
        &mut self,
        mut out: Vec<u8>,
        mut xref: Xref,
        root: i32,
        info: i32,
        id: [u8; 16],
    ) -> Vec<u8> {
        let xref_num = self.alloc();
        let xref_off = out.len() as u64;
        xref.insert(xref_num, (1, xref_off, 0));
        let size = xref_num + 1;
        let mut rows = Vec::with_capacity(size as usize * 8);
        let mut prev = [0u8; 7];
        for n in 0..size {
            let (t, a, b) = match xref.get(&n) {
                Some(&e) => e,
                None => (0, 0, if n == 0 { 65535 } else { 0 }),
            };
            let mut row = [0u8; 7];
            row[0] = t;
            row[1..5].copy_from_slice(&(a as u32).to_be_bytes());
            row[5..].copy_from_slice(&(b as u16).to_be_bytes());
            if self.compress_level > 0 {
                // keep: PNG predictor 2 (Up) on each row (`/Predictor 12`): mostly zeros
                rows.push(2);
                rows.extend(row.iter().zip(prev).map(|(x, p)| x.wrapping_sub(p)));
                prev = row;
            } else {
                rows.extend_from_slice(&row);
            }
        }
        let hex = id.iter().fold(String::new(), |mut s, b| {
            let _ = write!(s, "{b:02X}");
            s
        });
        let (data, filter) = if self.compress_level > 0 {
            (
                zlib_compress(&rows, self.compress_level),
                "/Filter /FlateDecode /DecodeParms << /Columns 7 /Predictor 12 >> ",
            )
        } else {
            (rows, "")
        };
        out.extend_from_slice(
            format!(
                "{xref_num} 0 obj\n<< /Type /XRef /Size {size} /W [1 4 2] /Root {root} 0 R /Info {info} 0 R /ID [<{hex}> <{hex}>] {filter}/Length {} >>\nstream\n",
                data.len()
            )
            .as_bytes(),
        );
        out.extend_from_slice(&data);
        out.extend_from_slice(b"\nendstream\nendobj\n");
        out.extend_from_slice(format!("startxref\n{xref_off}\n%%EOF\n").as_bytes());
        out
    }
}

/// Cross-reference entries: (type, field 2, field 3) per object number.
type Xref = BTreeMap<i32, (u8, u64, u32)>;

/// Bodies longer than this are digested in pieces of this size on worker threads.
const DIGEST_PIECE: usize = 64 << 10;

/// The MD5 of all objects in number order, for a deterministic `/ID` (SPEC §8): each
/// object's number and body, a body longer than [`DIGEST_PIECE`] by the MD5s of its
/// pieces, which are computed in parallel (a file of images would otherwise spend tens
/// of milliseconds in one MD5).
fn digest(objs: &BTreeMap<i32, Obj>) -> [u8; 16] {
    let pieces: Vec<&[u8]> = objs
        .values()
        .filter(|o| o.body.len() > DIGEST_PIECE)
        .flat_map(|o| o.body.chunks(DIGEST_PIECE))
        .collect();
    let mut sums = par_map(&pieces, |p| {
        let mut m = crate::md5::Md5::new();
        m.update(p);
        m.finish()
    })
    .into_iter();
    let mut m = crate::md5::Md5::new();
    for (n, o) in objs {
        m.update(&n.to_be_bytes());
        if o.body.len() > DIGEST_PIECE {
            for _ in o.body.chunks(DIGEST_PIECE) {
                m.update(&sums.next().unwrap_or_default());
            }
        } else {
            m.update(&o.body);
        }
    }
    m.finish()
}
