//! How notable a contact or a sighting is, for the "most notable" view: emergencies first, then
//! rare and strategic aircraft, then by role, with a bonus for coming close to home.

use crate::milinfo::Role;
use crate::sightings::Sighting;
use crate::tracks::Track;

/// Extra weight for the names `milinfo::notable` gives.
pub fn notable_weight(name: &str) -> u32 {
    match name {
        "AIR FORCE ONE" | "VC-25 PRESIDENTIAL" | "E-4B NIGHTWATCH" | "E-4B / VC-25A" => 100,
        "AIR FORCE TWO" | "E-6B TACAMO" | "B-2 SPIRIT" | "TU-160 BLACKJACK" => 90,
        "TU-95 BEAR" | "TU-22M BACKFIRE" | "U-2 DRAGON LADY" | "B-52 BOMBER" | "B-1B BOMBER" => 80,
        "RC-135 RECON" | "RQ-4 GLOBAL HAWK" | "A-50 MAINSTAY" | "SPECIAL AIR MISSION" => 70,
        _ => 60,
    }
}

pub fn role_weight(r: Role) -> u32 {
    match r {
        Role::Bomber => 50,
        Role::Isr => 45,
        Role::Fighter | Role::Warship => 40,
        Role::Uav => 35,
        Role::Drone => 30,
        Role::Tanker => 30,
        Role::CoastGuard => 25,
        Role::Auxiliary => 20,
        Role::Transport | Role::Helo | Role::Vessel => 15,
        Role::Utility => 10,
        Role::Trainer | Role::Unknown => 5,
    }
}

fn role_of_code(code: &str) -> Role {
    Role::ALL.into_iter().find(|r| r.code() == code).unwrap_or(Role::Unknown)
}

/// Up to 30 more the closer it comes, out to `radius_nm`.
fn near_bonus(range_nm: f64, radius_nm: f64) -> u32 {
    if radius_nm <= 0.0 || range_nm >= radius_nm {
        return 0;
    }
    (30.0 * (1.0 - range_nm / radius_nm)).round() as u32
}

/// A live track. `range_nm` is from home.
pub fn track_score(t: &Track, range_nm: f64, radius_nm: f64) -> u32 {
    let mut s = role_weight(t.info.role) + t.notable.map(notable_weight).unwrap_or(0) + near_bonus(range_nm, radius_nm);
    if t.emergency().is_some() {
        s += 500;
    }
    // A big warship (a carrier or a destroyer, not a patrol boat) stands out.
    if let Some(sh) = &t.c.ship
        && sh.role == Role::Warship
        && sh.length_m.is_some_and(|l| l >= 120)
    {
        s += 20;
    }
    s
}

pub fn sighting_score(s: &Sighting, radius_nm: f64) -> u32 {
    let mut v = role_weight(role_of_code(&s.role)) + s.notable.as_deref().map(notable_weight).unwrap_or(0) + near_bonus(s.min_nm, radius_nm);
    if s.emergency.is_some() {
        v += 500;
    }
    v
}

/// Why it ranks where it does, in a few words.
pub fn why(notable: Option<&str>, emergency: Option<&str>, role: Role) -> String {
    match (emergency, notable) {
        (Some(e), _) => e.to_string(),
        (None, Some(n)) => n.to_string(),
        (None, None) => role.name().to_string(),
    }
}

pub fn why_sighting(s: &Sighting) -> String {
    why(s.notable.as_deref(), s.emergency.as_deref(), role_of_code(&s.role))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rare_beats_role_and_close_beats_far() {
        assert!(notable_weight("E-4B NIGHTWATCH") > notable_weight("RC-135 RECON"));
        assert!(role_weight(Role::Bomber) > role_weight(Role::Transport));
        assert!(near_bonus(5.0, 150.0) > near_bonus(100.0, 150.0));
        assert_eq!(near_bonus(200.0, 150.0), 0);
        assert_eq!(role_of_code("NAV"), Role::Warship);
    }
}
