# Bending of a shelf

A shelf of length $L = 1.2\,\text{m}$ is clamped at $A$ and rests on a roller at $B$. A box presses on its middle with $F = 180\,\text{N}$. Find the largest stress in the shelf, and say whether it holds.

![](beam.svg)

| Quantity | Value | Unit |
|---|---|---|
| Young's modulus $E$ | 11 | GPa |
| Width $b$ | 250 | mm |
| Thickness $h$ | 18 | mm |

> [!info] Given
> The tip of a cantilever under an end load goes down by
> $$\delta = \frac{P\ell^3}{3EI} \tag{1}$$

**Step 1, the second moment of area.** The section is a rectangle:

$$I = \frac{bh^3}{12} = 1.215\cdot 10^{-7}\,\text{m}^4 \tag{2}$$

**Step 2, take the roller away.** Without it the end $B$ goes down under $F$. Add the slope at the middle times the rest of the length:

$$\begin{aligned}
\delta_F &= \frac{F(L/2)^3}{3EI} + \frac{F(L/2)^2}{2EI}\cdot\frac L2 \\
&= \frac{5FL^3}{48EI}
\end{aligned}$$

**Step 3, put the roller back.** Its push has to undo $\delta_F = \frac{5FL^3}{48EI}$, by (1):

$$\frac{R_B L^3}{3EI} = \frac{5FL^3}{48EI} \quad\Rightarrow\quad \boxed{R_B = \frac{5F}{16}}$$

**Step 4, the moment at the wall.** With $R_B = \frac{5F}{16}$ the clamp holds:

$$M_A = F\,\frac L2 - \frac{5F}{16}\,L = \frac{3FL}{16} = 40.5\,\text{N m}$$

The moment under the box is smaller, $\frac{5FL}{32}$, so the wall is where it breaks.

**Step 5, the stress.** At the top of the section, $y = h/2$:

$$\sigma = \frac{M_A\,y}{I} = 3.0\,\text{MPa}$$

**Step 6, compare.** Pine carries about 10 MPa along its fibres, so with 3.0 MPa it holds, more than three times over.
