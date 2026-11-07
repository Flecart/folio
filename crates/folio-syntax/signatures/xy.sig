# xy-pic (SPEC §5.8): \xymatrix@C=1pc{..} reads its setup (@atspec) and an
# alignment body in math; \ar and the 2-cells read their arrows from the tokens after them.
\xymatrix  m @marg=1 @alignarg=1 @atspec
\ar \POS \save \restore \xy \endxy -
\rtwocell \ltwocell \utwocell \dtwocell \drtwocell \dltwocell \urtwocell \ultwocell -
\rrtwocell \lltwocell \ddtwocell \uutwocell -
\SelectTips  m m
\UseAllTwocells \UseTwocells \UseHalfTwocells \CompileMatrices \NoCompileMatrices -
\SilentMatrices \NoisyMatrices -
\uppercurveobject \lowercurveobject \twocellhead \twocelltail \entrymodifiers  m
\xyoption  m
