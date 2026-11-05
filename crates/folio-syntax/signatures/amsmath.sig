# amsmath (amstext is loaded too)
{equation*}                    - @mathenv
{align} {align*} {flalign} {flalign*} {gather} {gather*}  - @mathenv @align
{multline} {multline*}         - @mathenv @align
{alignat} {alignat*} {xalignat} {xxalignat}  m @mathenv @align @targ=all
{split} {aligned} {gathered}   o @mathenv @align @targ=all
{alignedat}                    o m @mathenv @align @targ=all
{cases} {matrix} {pmatrix} {bmatrix} {Bmatrix} {vmatrix} {Vmatrix} {smallmatrix}  - @mathenv @align
{subarray}                     m @mathenv @align @targ=all
{subequations}                 -
\eqref                         m @targ=all @lenient
\tag                           s m @targ=all
\notag \nonumber
\intertext \shortintertext     m @targ=all
\dfrac \tfrac \cfrac \binom \dbinom \tbinom  m m @math
\genfrac                       m m m m m m @math
\overset \underset             m m @math
\sideset                       m m m @math
\substack                      m @math @alignarg=1
\boldsymbol \pmb               m @math
\operatorname                  s m @math
\operatornamewithlimits        m @math
\mspace \boxed                 m @math
\hdots                         - @ord
\DeclareMathOperator           - @def=mathop
\xrightarrow \xleftarrow       o m @math
\overleftrightarrow \underleftarrow \underrightarrow \underleftrightarrow  m @math
\dddot \ddddot                 m @math
\numberwithin                  o m m @targ=all
\allowdisplaybreaks            o @targ=all
\displaybreak                  o @targ=all
\mathclap \smashoperator       m @math
\lvert \lVert                  - @open
\rvert \rVert                  - @close
\iint \iiint \iiiint \idotsint - @op
\injlim \projlim \varinjlim \varprojlim \varliminf \varlimsup  - @op
\dotsb \dotsc \dotsi \dotsm \dotso  - @ord
\And                           - @bin
\implies \impliedby            - @rel
\mod \pod                      m @math
\hdotsfor                      o m @math
\raisetag                      m @targ=all
\leftroot \uproot              m @math
\thinspace \medspace \thickspace \negmedspace \negthickspace
