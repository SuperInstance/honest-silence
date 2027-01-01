//! The README's quick start, with prints: `cargo run --example quick_start`.
use honest_core::{ClockId, Stamp};
use honest_silence::{cost, Gate, Liveness, Send, Sender, StreamState, Tally, Watch};

fn main() {
    let rx = ClockId(0); // receiver's monotonic clock, ms
    let live = Liveness::new(5_000, 200, 50, 100).unwrap(); // s = 5 s, L = 200 ms, tick 50 ms, ±100 ppm
    let gate = Gate::new(30, 2, "lux").unwrap();
    let (mut tx, mut watch) = (Sender::new(live), Watch::new(live, rx));
    println!("beacon period p = {} ms", live.beacon_period());

    // the sender sees a steady room; it sends once, then beacons every p
    let mut arrivals = 0;
    for t in (0..20_000).step_by(50) {
        if let Send::Frame(f) = tx.tick(t, gate.classify(12)) {
            watch.on_frame(Stamp::new(rx, t + 120), f).unwrap();
            arrivals += 1;
            println!("sent at {t:>6} ms  seq {}  beacon {}", f.seq, f.beacon);
        }
    }
    assert_eq!(arrivals, 5); // the first frame and four beacons in 20 s
    let now = Stamp::new(rx, 20_000);
    assert_eq!(watch.state_at(now), Ok(StreamState::UnchangedCertified));
    println!("at 20,000 ms: {}", watch.state_at(now).unwrap().code());

    // then it dies: five seconds after the last arrival the stream is not calm
    let later = Stamp::new(rx, 30_000);
    assert_eq!(watch.state_at(later), Ok(StreamState::NotReporting));
    assert_eq!(
        watch.claim_unchanged(later).code(),
        "REFUSE-UNCERTIFIED-CLAIM"
    );
    println!(
        "at 30,000 ms: {}; a \"no change\" claim gets {}",
        watch.state_at(later).unwrap().code(),
        watch.claim_unchanged(later).code()
    );

    // the newest arrival was at 19,120 ms; the first instant whose age exceeds s
    let first = (19_120..30_000)
        .find(|&t| watch.state_at(Stamp::new(rx, t)) == Ok(StreamState::NotReporting))
        .unwrap();
    println!("NOT-REPORTING from {first} ms on");

    let mut tally = Tally::default();
    tally.add(watch.state_at(later).unwrap());
    assert_eq!((tally.unchanged_certified, tally.not_reporting), (0, 1));

    // what the beacons cost on a log with one silent hour
    let c = cost::BeaconCost::of_gaps([3_600_000], &live, 16);
    assert_eq!(c.beacons, 3_600_000 / cost::effective_period(&live));
    println!(
        "one silent hour: {} beacons, {} bytes at 16 bytes each",
        c.beacons, c.bytes
    );
}
