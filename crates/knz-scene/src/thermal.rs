//! Four-tier OS thermal ladder (`Nominal`, `Fair`, `Serious`, `Critical`).
//!
//! Governs render scale caps, PiP redraw cadence, route chevron animation, and
//! non-gesture frame pacing without EVER toggling MSAA sample count at runtime
//! (MSAA stays fixed at surface/pipeline creation time).

use crate::pip::PIP_MIN_REDRAW_INTERVAL_S;

/// Native backing-store scale cap at `ThermalTier::Nominal` (Gem #8: cuts
/// shaded pixels 2.25× and MSAA RAM from ~115 MB to ~51 MB on 3× phones).
pub const NATIVE_SCALE_CAP: f32 = 2.0;

/// Four-tier thermal state mapped from iOS `ProcessInfo.ThermalState` and
/// Android `PowerManager` thermal status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[repr(u8)]
pub enum ThermalTier {
    /// Full fidelity: 60 fps animations, 30 fps Cruise, 30 Hz PiP, 2.0× scale cap.
    #[default]
    Nominal = 0,
    /// Mild savings: 30 fps Cruise, 15 Hz PiP, 1.75× scale cap.
    Fair = 1,
    /// Thermal relief: 30 fps cap for all non-gesture motion, 10 Hz PiP,
    /// 1.5× scale cap, pause route chevron flow.
    Serious = 2,
    /// Survival mode: 20–30 fps cap, freeze PiP to static preview snapshot,
    /// 1.25× scale cap, pause non-essential animations.
    Critical = 3,
}

impl ThermalTier {
    /// Parses a numeric tier (`0..=3`).
    pub fn from_u8(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::Nominal),
            1 => Some(Self::Fair),
            2 => Some(Self::Serious),
            3 => Some(Self::Critical),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Nominal => "nominal",
            Self::Fair => "fair",
            Self::Serious => "serious",
            Self::Critical => "critical",
        }
    }

    /// Maximum native backing-store render scale (`<= 2.0×`).
    pub fn scale_cap(self) -> f32 {
        match self {
            Self::Nominal => NATIVE_SCALE_CAP,
            Self::Fair => 1.75,
            Self::Serious => 1.5,
            Self::Critical => 1.25,
        }
    }

    /// Target maximum offscreen PiP Pass 1 redraw cadence in Hz (`0` = frozen static snapshot).
    pub fn pip_hz(self) -> u32 {
        match self {
            Self::Nominal => 30,
            Self::Fair => 15,
            Self::Serious => 10,
            Self::Critical => 0,
        }
    }

    /// Minimum elapsed seconds between consecutive Pass 1 offscreen PiP redraws.
    pub fn pip_min_redraw_interval_s(self) -> f32 {
        match self {
            Self::Nominal => PIP_MIN_REDRAW_INTERVAL_S,
            Self::Fair => 1.0 / 15.0,
            Self::Serious => 1.0 / 10.0,
            Self::Critical => f32::INFINITY,
        }
    }

    /// True when PiP freezes to its static preview snapshot after the initial render
    /// of the current transition (`Critical`).
    pub fn pip_frozen(self) -> bool {
        self == Self::Critical
    }

    /// True when route ribbon chevron flow is paused to save GPU/battery (`Serious` / `Critical`).
    pub fn pause_chevrons(self) -> bool {
        matches!(self, Self::Serious | Self::Critical)
    }

    /// True when all non-gesture motion is capped at `KNZ_PACING_SLOW` (`Serious` / `Critical`).
    pub fn cap_non_gesture_pacing_slow(self) -> bool {
        matches!(self, Self::Serious | Self::Critical)
    }

    /// True when non-essential animations (halo fade, progressive ease, label settling) pause (`Critical`).
    pub fn pause_non_essential_animations(self) -> bool {
        self == Self::Critical
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thermal_tiers_step_down_monotonically() {
        let tiers = [ThermalTier::Nominal, ThermalTier::Fair, ThermalTier::Serious, ThermalTier::Critical];
        for (i, &tier) in tiers.iter().enumerate() {
            assert_eq!(ThermalTier::from_u8(i as u8), Some(tier));
        }
        assert_eq!(ThermalTier::from_u8(4), None);

        assert_eq!(ThermalTier::Nominal.scale_cap(), 2.0);
        assert_eq!(ThermalTier::Fair.scale_cap(), 1.75);
        assert_eq!(ThermalTier::Serious.scale_cap(), 1.5);
        assert_eq!(ThermalTier::Critical.scale_cap(), 1.25);

        assert_eq!(ThermalTier::Nominal.pip_hz(), 30);
        assert_eq!(ThermalTier::Fair.pip_hz(), 15);
        assert_eq!(ThermalTier::Serious.pip_hz(), 10);
        assert_eq!(ThermalTier::Critical.pip_hz(), 0);

        assert!(!ThermalTier::Nominal.pause_chevrons());
        assert!(!ThermalTier::Fair.pause_chevrons());
        assert!(ThermalTier::Serious.pause_chevrons());
        assert!(ThermalTier::Critical.pause_chevrons());

        assert!(!ThermalTier::Serious.pip_frozen());
        assert!(ThermalTier::Critical.pip_frozen());
        assert!(!ThermalTier::Serious.pause_non_essential_animations());
        assert!(ThermalTier::Critical.pause_non_essential_animations());
    }
}
