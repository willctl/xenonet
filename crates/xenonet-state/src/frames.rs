//! How long a film of the day is, as the page's src/shared/frames.js has it,
//! for the console's scripts. The frames and the posters' sizes are the
//! page's and Desktop's alone.

use xenonet_text::units::round;

pub const FILM_SECONDS: (f64, f64, f64) = (15.0, 30.0, 20.0);
pub const FILM_CARDS_MS: f64 = 8000.0;

/// How long a film is, cards included: a whole number of seconds from 15
/// to 30, 20 when it isn't said (or rounds to nothing).
pub fn film_seconds(total: f64) -> f64 {
    let (min, max, default) = FILM_SECONDS;
    let r = round(total);
    let r = if r == 0.0 || r.is_nan() { default } else { r };
    min.max(max.min(r))
}

pub fn film_play_seconds(total: f64) -> f64 {
    film_seconds(total) - FILM_CARDS_MS / 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn film_lengths() {
        assert_eq!(film_seconds(f64::NAN), 20.0);
        assert_eq!(film_seconds(5.0), 15.0);
        assert_eq!(film_seconds(90.0), 30.0);
        assert_eq!(film_seconds(0.2), 20.0);
        assert_eq!(film_play_seconds(15.0), 7.0);
    }
}
