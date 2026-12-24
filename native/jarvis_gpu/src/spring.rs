//! Exact analytical critically damped spring solver (zeta = 1.0, strictly zero overshoot).
//!
//! Closed-form solution for x'' + 2*omega*x' + omega^2*(x - target) = 0:
//!   d0 = x - target
//!   c  = v + omega * d0
//!   e  = exp(-omega * dt)
//!   x' = target + (d0 + c * dt) * e
//!   v' = (v - omega * c * dt) * e
//!
//! Unconditionally stable and identical at 60Hz, 120Hz, 144Hz, and 240Hz.

#![allow(dead_code)]

#[derive(Clone, Copy, Debug)]
pub struct Spring {
    pub value: f32,
    pub target: f32,
    pub velocity: f32,
    pub omega: f32,
}

impl Spring {
    pub const OMEGA_EXPAND: f32 = 13.6;
    pub const OMEGA_RETRACT: f32 = 16.0;

    pub fn new(initial: f32, omega: f32) -> Self {
        Self {
            value: initial,
            target: initial,
            velocity: 0.0,
            omega,
        }
    }

    pub fn set_target(&mut self, target: f32, omega: f32) {
        self.target = target;
        self.omega = omega;
    }

    pub fn step(&mut self, dt: f32) -> bool {
        self.step_eps(dt, 0.04)
    }

    pub fn step_eps(&mut self, dt: f32, eps: f32) -> bool {
        let dt = dt.clamp(0.0005, 0.05);
        let d0 = self.value - self.target;
        if d0.abs() < eps && self.velocity.abs() < eps {
            self.value = self.target;
            self.velocity = 0.0;
            return false;
        }
        let w = self.omega.max(1.0);
        let c = self.velocity + w * d0;
        let e = (-w * dt).exp();
        self.value = self.target + (d0 + c * dt) * e;
        self.velocity = (self.velocity - w * c * dt) * e;

        if (self.value - self.target).abs() < eps && self.velocity.abs() < eps {
            self.value = self.target;
            self.velocity = 0.0;
            false
        } else {
            true
        }
    }

    pub fn is_animating(&self) -> bool {
        self.is_animating_eps(0.04)
    }

    pub fn is_animating_eps(&self, eps: f32) -> bool {
        (self.value - self.target).abs() >= eps || self.velocity.abs() >= eps
    }
}
