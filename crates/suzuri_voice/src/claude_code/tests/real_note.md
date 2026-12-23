---
subject: mechanics
---
# Springs and swings

What I need for the test on oscillations. All values are from the made-up exercise with the block and the spring.

## Block on a slope

A block of mass $m = 2\ \mathrm{kg}$ slides down a slope of angle $\alpha = 30°$ and length $s = 1.6\ \mathrm{m}$.
The friction coefficient is $\mu = 0.2$.

$$ N = m g \cos\alpha = 17.0\ \mathrm{N} $$

$$ F_f = \mu N = 3.4\ \mathrm{N} $$

Along the slope, with the axis pointing down:

$$ m a = m g \sin\alpha - \mu m g \cos\alpha $$

$$ a = g(\sin\alpha - \mu\cos\alpha) = 3.21\ \mathrm{m/s^2} $$

The mass cancels, so a heavier block arrives at the same time.

> [!warning] Direction of the friction
> Friction points against the motion, not against gravity.
> If the block is pushed up the slope, friction points down.

- time for the slope: $t = \sqrt{2 s / a} = 1.0\ \mathrm{s}$
- speed at the end: $v = a t = 3.2\ \mathrm{m/s}$

## Spring and block

The block hits a spring of stiffness $k = 800\ \mathrm{N/m}$ on flat ground without friction.

$$ \frac{1}{2} m v^2 = \frac{1}{2} k x^2 $$

$$ x = v \sqrt{\frac{m}{k}} = 0.16\ \mathrm{m} $$

The raw readings of the second run are in @READINGS and I still have to copy them.
The light goes on and the block is released @at 3 seconds, then the camera starts.

### Equation of motion

Newton for the block on the spring:

$$ m \ddot{x} = -k x $$

$$ \omega = \sqrt{\frac{k}{m}} = 20\ \mathrm{rad/s} $$

$$ T = \frac{2\pi}{\omega} = 0.31\ \mathrm{s} $$

The frequency is $f = 1/T = 3.2\ \mathrm{Hz}$.

## Simple pendulum

A small ball of mass $m$ hangs on a thread of length $L$. The angle from the vertical is $\theta$.

The weight has a part along the arc:

$$ F_t = -m g \sin\theta $$

The path along the arc is $L\theta$, so

$$ m L \ddot{\theta} = -m g \sin\theta $$

For small angles $\sin\theta \approx \theta$:

$$ \ddot{\theta} + \frac{g}{L}\,\theta = 0 $$

This has the same form as the spring, with $g/L$ in the place of $k/m$:

$$ \omega_0 = \sqrt{\frac{g}{L}} $$

$$ T_0 = 2\pi\sqrt{\frac{g}{L}} $$

| $L$ in m | $T_0$ in s |
|---|---|
| 0.25 | 1.00 |
| 1.00 | 2.01 |
| 4.00 | 4.01 |

Four times the length gives twice the period.

> [!note] Limit of the small angle
> At 20 degrees the error of the period is below one percent.

### Damped swing

With a drag force proportional to the speed, the amplitude falls as

$$ \theta(t) = \theta_0\, e^{-t/\tau} $$

The time constant is $\tau = 40\ \mathrm{s}$, read from the plot.
After one time constant the amplitude is down to 37 percent.

## Practice: ball on a thread

A ball of $0.5\ \mathrm{kg}$ hangs on a thread of $1.2\ \mathrm{m}$. It is let go at 60 degrees from rest.

![[ball.png]]

1. How fast is it at the lowest point?
2. How large is the tension in the thread there?

### Solution

The ball falls by $h = L(1 - \cos 60°) = 0.6\ \mathrm{m}$.

$$ v = \sqrt{2 g h} = 3.43\ \mathrm{m/s} $$

At the lowest point the thread also has to bend the path:

$$ S - m g = \frac{m v^2}{L} $$

$$ S = m g + \frac{m v^2}{L} = 9.81\ \mathrm{N} $$

So the tension is twice the weight, whatever the length of the thread.

## To do

- ask why the period does not depend on the mass
- redo the slope with $\mu = 0.4$
