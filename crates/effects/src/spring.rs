//! Analytic damped springs. A step is exact for a constant target over `dt`, so simulating at any
//! step size lands on the same curve (up to target changes between steps), and results never
//! depend on frame rate.

/// A spring described the way designers tune them: `response` is roughly how long a move takes
/// (the undamped period, in seconds) and `damping` is the damping ratio (1 = critically damped,
/// no overshoot; below 1 bounces).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spring {
    pub response: f64,
    pub damping: f64,
}

impl Spring {
    pub const fn new(response: f64, damping: f64) -> Self {
        Self { response, damping }
    }

    /// Advances position `x` with velocity `v` toward `target` by `dt` seconds.
    pub fn step(&self, x: f64, v: f64, target: f64, dt: f64) -> (f64, f64) {
        if dt <= 0.0 {
            return (x, v);
        }
        if self.response <= 1e-6 {
            return (target, 0.0);
        }
        let w = std::f64::consts::TAU / self.response;
        let z = self.damping.max(0.0);
        let a = x - target;
        if (z - 1.0).abs() < 1e-6 {
            // Critically damped: x(t) = target + (a + b t) e^{-wt}, b = v + w a.
            let b = v + w * a;
            let e = (-w * dt).exp();
            let nx = target + (a + b * dt) * e;
            let nv = (b - w * (a + b * dt)) * e;
            (nx, nv)
        } else if z < 1.0 {
            let wd = w * (1.0 - z * z).sqrt();
            let b = (v + z * w * a) / wd;
            let e = (-z * w * dt).exp();
            let (s, c) = (wd * dt).sin_cos();
            let nx = target + e * (a * c + b * s);
            let nv = e * ((b * wd - z * w * a) * c - (a * wd + z * w * b) * s);
            (nx, nv)
        } else {
            // Overdamped: two real roots r1, r2.
            let d = w * (z * z - 1.0).sqrt();
            let r1 = -z * w + d;
            let r2 = -z * w - d;
            let c2 = (v - r1 * a) / (r2 - r1);
            let c1 = a - c2;
            let (e1, e2) = ((r1 * dt).exp(), (r2 * dt).exp());
            (target + c1 * e1 + c2 * e2, c1 * r1 * e1 + c2 * r2 * e2)
        }
    }
}

/// A [`Spring`] precomputed for a fixed time step `dt`, avoiding repeated `exp`/`sin_cos`/`sqrt`
/// calls in tight simulation loops (120 Hz camera, 240 Hz cursor).
#[derive(Debug, Clone, Copy)]
pub struct FixedStepSpring {
    kind: FixedStepKind,
}

#[derive(Debug, Clone, Copy)]
enum FixedStepKind {
    Noop,
    Snap,
    Critical { w: f64, dt: f64, e: f64 },
    Underdamped { zw: f64, wd: f64, inv_wd: f64, e: f64, s: f64, c: f64 },
    Overdamped { r1: f64, r2: f64, inv_dr: f64, e1: f64, e2: f64 },
}

impl FixedStepSpring {
    pub fn new(spring: Spring, dt: f64) -> Self {
        if dt <= 0.0 {
            return Self { kind: FixedStepKind::Noop };
        }
        if spring.response <= 1e-6 {
            return Self { kind: FixedStepKind::Snap };
        }
        let w = std::f64::consts::TAU / spring.response;
        let z = spring.damping.max(0.0);
        let kind = if (z - 1.0).abs() < 1e-6 {
            FixedStepKind::Critical { w, dt, e: (-w * dt).exp() }
        } else if z < 1.0 {
            let wd = w * (1.0 - z * z).sqrt();
            let zw = z * w;
            let e = (-zw * dt).exp();
            let (s, c) = (wd * dt).sin_cos();
            FixedStepKind::Underdamped { zw, wd, inv_wd: 1.0 / wd, e, s, c }
        } else {
            let d = w * (z * z - 1.0).sqrt();
            let r1 = -z * w + d;
            let r2 = -z * w - d;
            FixedStepKind::Overdamped { r1, r2, inv_dr: 1.0 / (r2 - r1), e1: (r1 * dt).exp(), e2: (r2 * dt).exp() }
        };
        Self { kind }
    }

    #[inline]
    pub fn step(&self, x: f64, v: f64, target: f64) -> (f64, f64) {
        match self.kind {
            FixedStepKind::Noop => (x, v),
            FixedStepKind::Snap => (target, 0.0),
            FixedStepKind::Critical { w, dt, e } => {
                let a = x - target;
                let b = v + w * a;
                let ab = a + b * dt;
                (target + ab * e, (b - w * ab) * e)
            }
            FixedStepKind::Underdamped { zw, wd, inv_wd, e, s, c } => {
                let a = x - target;
                let b = (v + zw * a) * inv_wd;
                let nx = target + e * (a * c + b * s);
                let nv = e * ((b * wd - zw * a) * c - (a * wd + zw * b) * s);
                (nx, nv)
            }
            FixedStepKind::Overdamped { r1, r2, inv_dr, e1, e2 } => {
                let a = x - target;
                let c2 = (v - r1 * a) * inv_dr;
                let c1 = a - c2;
                (target + c1 * e1 + c2 * e2, c1 * r1 * e1 + c2 * r2 * e2)
            }
        }
    }

    #[inline]
    pub fn step_state(&self, state: &mut SpringState, target: f64) {
        let (x, v) = self.step(state.x, state.v, target);
        state.x = x;
        state.v = v;
    }
}

/// Position and velocity of one spring-driven value.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SpringState {
    pub x: f64,
    pub v: f64,
}

impl SpringState {
    pub fn at(x: f64) -> Self {
        Self { x, v: 0.0 }
    }
    pub fn step(&mut self, spring: Spring, target: f64, dt: f64) {
        let (x, v) = spring.step(self.x, self.v, target, dt);
        self.x = x;
        self.v = v;
    }
}

/// Smoothstep-style easing helpers used by ripples and fades.
pub fn ease_out_cubic(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

pub fn smoothstep(e0: f64, e1: f64, x: f64) -> f64 {
    if e1 <= e0 {
        return if x < e0 { 0.0 } else { 1.0 };
    }
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(spring: Spring, dt: f64, secs: f64) -> Vec<f64> {
        let mut s = SpringState::at(0.0);
        let mut out = Vec::new();
        let steps = (secs / dt).round() as usize;
        for _ in 0..steps {
            s.step(spring, 1.0, dt);
            out.push(s.x);
        }
        out
    }

    #[test]
    fn critically_damped_settles_without_overshoot() {
        let xs = run(Spring::new(0.5, 1.0), 1.0 / 240.0, 2.0);
        assert!(xs.iter().all(|&x| x <= 1.0 + 1e-9), "no overshoot");
        assert!(xs.windows(2).all(|w| w[1] >= w[0] - 1e-12), "monotonic");
        assert!((xs.last().unwrap() - 1.0).abs() < 1e-3, "settled");
    }

    #[test]
    fn underdamped_overshoots_and_settles() {
        let xs = run(Spring::new(0.4, 0.5), 1.0 / 240.0, 3.0);
        assert!(xs.iter().cloned().fold(0.0, f64::max) > 1.05);
        assert!((xs.last().unwrap() - 1.0).abs() < 1e-3);
    }

    #[test]
    fn overdamped_is_slow_but_monotonic() {
        let xs = run(Spring::new(0.4, 2.0), 1.0 / 240.0, 4.0);
        assert!(xs.windows(2).all(|w| w[1] >= w[0] - 1e-12));
        assert!((xs.last().unwrap() - 1.0).abs() < 1e-2);
    }

    #[test]
    fn step_size_does_not_change_the_curve_for_a_constant_target() {
        for damping in [0.5, 1.0, 1.7] {
            let spring = Spring::new(0.6, damping);
            let fine = run(spring, 1.0 / 480.0, 1.0);
            let coarse = run(spring, 1.0 / 30.0, 1.0);
            assert!((fine.last().unwrap() - coarse.last().unwrap()).abs() < 1e-9, "damping {damping}");
        }
    }

    #[test]
    fn zero_response_snaps() {
        let (x, v) = Spring::new(0.0, 1.0).step(0.0, 5.0, 3.0, 0.01);
        assert_eq!((x, v), (3.0, 0.0));
    }

    #[test]
    fn fixed_step_spring_matches_analytic_spring() {
        for damping in [0.5, 1.0, 1.8] {
            let spring = Spring::new(0.6, damping);
            let dt = 1.0 / 240.0;
            let fixed = FixedStepSpring::new(spring, dt);
            let (mut a, mut b) = (SpringState::at(0.0), SpringState::at(0.0));
            for i in 0..480 {
                let target = if i < 200 { 1.0 } else { -0.4 };
                a.step(spring, target, dt);
                fixed.step_state(&mut b, target);
                assert!((a.x - b.x).abs() < 1e-12 && (a.v - b.v).abs() < 1e-11, "damping {damping} step {i}");
            }
        }
        assert_eq!(smoothstep(1.0, 1.0, 0.5), 0.0);
        assert_eq!(smoothstep(1.0, 1.0, 1.0), 1.0);
    }
}
