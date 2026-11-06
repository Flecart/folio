//! algorithmic (SPEC §5.8): one line per statement, keywords in bold.

use super::{Call, EnvCall, Module};
use crate::build::Builder;
use crate::tree::{FontDecl, Node, Series};

/// The module.
pub(crate) const MODULE: Module = Module {
    packages: &["algorithmic"],
    commands: &[
        (
            &[
                "STATE", "REQUIRE", "ENSURE", "RETURN", "ENDIF", "ENDFOR", "ENDWHILE", "ENDLOOP",
                "ELSE", "LOOP", "IF", "ELSIF", "FOR", "FORALL", "WHILE", "REPEAT", "UNTIL",
                "PRINT",
            ],
            statement,
        ),
        (&["COMMENT"], comment),
    ],
    environments: &[(&["algorithmic"], algorithmic)],
    ..Module::EMPTY
};

/// algorithmic's statements: a new line with the keyword in bold.
fn statement(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    let args = &call.cmd.args;
    let a = |i: usize| args.get(i);
    let name = call.name;
    // algorithmic's statements: a new line with the keyword in bold
    let kw = match name {
        "STATE" => "",
        "REQUIRE" => "Require:",
        "ENSURE" => "Ensure:",
        "RETURN" => "return",
        "ENDIF" => "end if",
        "ENDFOR" => "end for",
        "ENDWHILE" => "end while",
        "ENDLOOP" => "end loop",
        "ELSE" => "else",
        "LOOP" => "loop",
        "IF" => "if",
        "ELSIF" => "else if",
        "FOR" => "for",
        "FORALL" => "for all",
        "WHILE" => "while",
        "REPEAT" => "repeat",
        "UNTIL" => "until",
        _ => "print",
    };
    out.push(Node::ParBreak);
    out.push(Node::NoIndent);
    if !kw.is_empty() {
        let mut g = vec![Node::Font(FontDecl::Series(Series::Bold))];
        g.extend(crate::build::words_nodes(kw));
        out.push(Node::Group(g));
        out.push(Node::Space);
    }
    if matches!(name, "IF" | "ELSIF" | "FOR" | "FORALL" | "WHILE" | "UNTIL") {
        out.extend(b.conv_arg(a(0)));
        let then = match name {
            "IF" | "ELSIF" => " then",
            "UNTIL" => "",
            _ => " do",
        };
        if !then.is_empty() {
            out.push(Node::Space);
            let mut g = vec![Node::Font(FontDecl::Series(Series::Bold))];
            g.extend(crate::build::words_nodes(then.trim()));
            out.push(Node::Group(g));
        }
    }
    true
}

fn comment(b: &mut Builder<'_>, call: &Call<'_>, out: &mut Vec<Node>) -> bool {
    let args = &call.cmd.args;
    let a = |i: usize| args.get(i);
    out.push(Node::HFill(1));
    out.push(Node::Text("\u{25b7}".into()));
    out.push(Node::Space);
    out.extend(b.conv_arg(a(0)));
    true
}

fn algorithmic(b: &mut Builder<'_>, call: &EnvCall<'_>, out: &mut Vec<Node>) -> bool {
    let e = call.env;
    // algorithmic: one line per statement
    let mut body = Vec::new();
    b.list(&e.body, &mut body);
    out.push(Node::ParBreak);
    out.push(Node::Group(body));
    out.push(Node::ParBreak);
    true
}
