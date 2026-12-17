//! The frames a second the map page shows.

use m2_web::frames::FrameRate;

/// Frames every `step` milliseconds from 0 to `until`.
fn counted(step: f64, until: f64) -> FrameRate {
    let mut rate = FrameRate::default();
    let mut now = 0.0;
    while now <= until {
        rate.frame(now);
        now += step;
    }
    rate
}

#[test]
fn nothing_is_said_before_a_whole_second() {
    assert_eq!(FrameRate::default().rate(), None);
    assert_eq!(counted(16.0, 990.0).rate(), None);
}

#[test]
fn a_second_of_frames_gives_their_rate() {
    let sixty = counted(1000.0 / 60.0, 1100.0)
        .rate()
        .expect("a second counted");
    assert!((sixty - 60.0).abs() < 1.0, "{sixty}");
    let ten = counted(100.0, 1050.0).rate().expect("a second counted");
    assert!((ten - 10.0).abs() < 0.01, "{ten}");
}

#[test]
fn each_second_is_counted_afresh() {
    let mut rate = counted(10.0, 1000.0);
    assert!((rate.rate().unwrap() - 100.0).abs() < 0.01);
    // A slow second after a fast one: four frames in it.
    for now in [1250.0, 1500.0, 1750.0, 2000.0] {
        rate.frame(now);
    }
    assert!((rate.rate().unwrap() - 4.0).abs() < 0.01);
    // A page hidden for half a minute: a frame then, and the rate says so.
    rate.frame(32_000.0);
    assert!(rate.rate().unwrap() < 0.1);
}

#[test]
fn the_rate_is_said_in_words() {
    assert_eq!(FrameRate::default().said(), None);
    assert_eq!(
        counted(1000.0 / 60.0, 1100.0).said().as_deref(),
        Some("60 frames a second")
    );
    assert_eq!(
        counted(1000.0, 1000.0).said().as_deref(),
        Some("1 frame a second")
    );
    assert_eq!(
        counted(4000.0, 4000.0).said().as_deref(),
        Some("0 frames a second")
    );
}
