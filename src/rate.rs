//! Finds the bitrate the network can carry, from when each frame was sent and when the browser had it.
//!
//! A full link shows as a queue: every frame has to wait for the ones before it. The shortest wait of the recent frames is
//! what counts, because a lost packet delays only its own frame, however often that happens. How long a frame itself takes
//! says little: on a slow link, a large one takes long without any queue.
//!
//! Wireless links also pause for a moment now and then. That leaves a queue too, but one that then empties at full speed, so
//! the bitrate only goes down when frames kept coming slowly.
use std::collections::{BTreeMap, VecDeque};

pub const START: u64 = 20_000_000;
pub const MAX: u64 = 50_000_000;
const MIN: u64 = 1_000_000;

const MS: u64 = 1_000_000; // times are in nanoseconds
/// Queueing delay that means the link is full.
const FULL: u64 = 30 * MS;
/// Queueing delay below which the bitrate may rise.
const FREE: u64 = 15 * MS;
/// Frames this recent tell the current queueing delay.
const RECENT: u64 = 150 * MS;
/// But never judge by fewer frames than this, however old: on a badly overloaded link they come rarely.
const FEWEST: usize = 4;
/// Time over which speed is measured.
const SPAN: u64 = 300 * MS;
/// Silence that means more than a pause.
const SILENT: u64 = 200 * MS;
/// Queueing delay at which emptying the queue would take too long, so that starting over is better.
const HOPELESS: u64 = 400 * MS;
/// A new start has to wait for the same queue, so the next one only comes after this long.
const PATIENCE: u64 = 3_000 * MS;
/// Complete frames that the browser may have, including the one it is decoding. A second one waiting made Firefox slower.
const UNDECODED: u32 = 1;
/// Some decoders give up a picture only once they got the next one or more. What is still missing when nothing was sent,
/// received or decoded for this long is held back, not waiting.
const QUIET: u64 = 80 * MS;
/// Without a pause in the picture there is no such moment, so make one after this many frames.
const PAUSE_AFTER: u32 = 20;
const PAUSE: u64 = 130 * MS;
/// More than this is a decoder that is merely slow.
const MOST_HELD: u32 = 4;
const RAISE_EVERY: u64 = 250 * MS;
/// How long to remember where the link was full.
const CEILING_AGE: u64 = 20_000 * MS;
/// The shortest round trip is remembered per second, for this many seconds.
const BASE_SECONDS: usize = 20;

struct Arrival {
    at: u64,
    /// How long the frame had to wait for those before it.
    waited: u64,
    /// How long it took after that.
    took: u64,
    bytes: u64,
}

pub struct Rate {
    target: u64,
    /// The viewer wants no more than this.
    most: u64,
    /// Sent but not yet arrived: time sent and size, by sequence.
    on_the_way: BTreeMap<u32, (u64, u64)>,
    arrivals: VecDeque<Arrival>,
    sent: VecDeque<(u64, u64)>,
    /// Shortest round trip in each recent second.
    round_trips: VecDeque<(u64, u64)>,
    /// What to go back to quickly after a pause.
    normal: u64,
    /// Speed of the link when it was last full, and when that was.
    ceiling: Option<(u64, u64)>,
    /// After lowering, the queue needs time to empty before it says anything new.
    settled: u64,
    /// Queueing delay when that was last looked at.
    queue: u64,
    raised: u64,
    /// Until then, the queue given up last may still be in the way.
    restarting: u64,
    /// Nothing gets through, so more frames would only have to wait until then.
    held_back: u64,
    /// Sequence of the frame to be sent next.
    next: u32,
    /// All frames before this one are decoded or given up.
    decoded: u32,
    /// Frames that the decoder holds back.
    held: u32,
    /// When the browser last decoded something.
    decoded_at: u64,
    /// Sequence before which to pause.
    pause_before: u32,
}

impl Rate {
    pub fn new(most: u64) -> Self {
        let most = most.clamp(MIN, MAX);
        Self {
            target: START.min(most),
            most,
            on_the_way: BTreeMap::new(),
            arrivals: VecDeque::new(),
            sent: VecDeque::new(),
            round_trips: VecDeque::new(),
            normal: START.min(most),
            ceiling: None,
            settled: 0,
            queue: 0,
            raised: 0,
            restarting: 0,
            held_back: 0,
            next: 0,
            decoded: 0,
            held: 0,
            decoded_at: 0,
            pause_before: PAUSE_AFTER,
        }
    }

    /// Bitrate to encode at now, in bits per second.
    pub fn target(&self) -> u64 {
        self.target
    }

    /// How long frames had to wait when the bitrate was last lowered, in nanoseconds.
    pub fn queue(&self) -> u64 {
        self.queue
    }

    /// Whether the browser is so far behind that everything on its way should be given up.
    pub fn hopeless(&self, now: u64) -> bool {
        now >= self.restarting && self.on_the_way.values().next().is_some_and(|s| now - s.0 > self.base() + HOPELESS)
    }

    /// `round_trip` is what QUIC measured last, for a single packet.
    pub fn sent(&mut self, now: u64, sequence: u32, bytes: usize, round_trip: u64) {
        let second = now / (1000 * MS);
        match self.round_trips.back_mut() {
            Some(last) if last.0 == second => last.1 = last.1.min(round_trip),
            _ => self.round_trips.push_back((second, round_trip)),
        }
        while self.round_trips.front().is_some_and(|f| f.0 + (BASE_SECONDS as u64) < second) {
            self.round_trips.pop_front();
        }
        // Before that many frames the decoder may still be starting.
        if self.next >= self.pause_before
            && self.on_the_way.is_empty()
            && self.arrivals.back().is_some_and(|a| now > a.at.max(self.decoded_at) + QUIET)
        {
            self.held = (self.next - self.decoded).min(MOST_HELD);
        }
        self.sent.push_back((now, bytes as u64));
        while self.sent.front().is_some_and(|s| s.0 + SPAN < now) {
            self.sent.pop_front();
        }
        self.on_the_way.insert(sequence, (now, bytes as u64));
        self.next = sequence + 1;

        // On a link that suddenly became slow, it takes long until enough frames have arrived to tell. A lost packet takes
        // another round trip, and a wireless link may pause, so only later than that is a frame overdue, and only several at
        // once mean a queue.
        let Some(&(at, _)) = self.on_the_way.values().nth(FEWEST - 1) else {
            return;
        };
        if now - at > 2 * self.base() + 2 * FULL {
            self.held_back = now + self.base() + PAUSE;
        }
        if now - at > 2 * self.base() + SILENT && now >= self.settled.max(self.restarting) {
            // The link was busy ever since that frame was sent. It may also just have paused, so this is no ceiling.
            let bytes: u64 = self.arrivals.iter().filter(|a| a.at > at).map(|a| a.bytes).sum();
            self.lower(now, now - at - self.base(), bytes * 8 * 1000 / ((now - at) / MS), 4);
        }
    }

    pub fn arrived(&mut self, now: u64, sequence: u32) {
        let Some((at, bytes)) = self.on_the_way.remove(&sequence) else { return };
        self.held_back = 0;
        let waited = self.arrivals.back().map_or(0, |a| a.at.saturating_sub(at + self.base()));
        let took = now.saturating_sub(at + self.base() + waited);
        self.arrivals.push_back(Arrival {
            at: now,
            waited,
            took,
            bytes,
        });
        while self.arrivals.len() > FEWEST && self.arrivals[0].at + SPAN < now {
            self.arrivals.pop_front();
        }
        if self.arrivals.len() < FEWEST {
            return;
        }
        let recent = self.arrivals.iter().rev().enumerate();
        let recent = recent.filter(|(i, a)| *i < FEWEST || a.at + RECENT >= now).map(|(_, a)| a.waited);
        self.judge(now, recent.min().unwrap());
    }

    fn judge(&mut self, now: u64, queue: u64) {
        if now < self.settled {
            return;
        }
        if queue > FULL && queue < self.queue * 9 / 10 {
            // Emptying already; a lower bitrate would only waste the link.
            self.queue = queue;
            self.settled = now + SPAN / 3;
        } else if queue > FULL {
            let speed = self.speed();
            if speed * 8 / 10 < self.target {
                self.lower(now, queue, speed, 2);
            }
        } else if queue < FREE && now >= self.raised + RAISE_EVERY {
            self.raise(now);
        }
    }

    /// How fast the link was lately, from the frames that kept it busy: others are too small to tell. Without the one that took
    /// longest, which may have met a pause. If none are left, there is no limit to be seen.
    fn speed(&self) -> u64 {
        let busy = self.arrivals.iter().filter(|a| a.waited > 0 || a.took > FULL).map(|a| (a.took, a.bytes));
        let longest = busy.clone().max().unwrap_or_default();
        let (time, bytes) = busy.fold((0, 0), |sum, a| (sum.0 + a.0, sum.1 + a.1));
        if bytes == longest.1 {
            return u64::MAX / 8;
        }
        (bytes - longest.1) * 8 * 1_000_000 / ((time - longest.0) / 1000).max(1)
    }

    /// The browser has decoded this frame.
    pub fn decoded(&mut self, now: u64, sequence: u32) {
        self.decoded_at = now;
        self.decoded = self.decoded.max(sequence.saturating_add(1)).min(self.next);
    }

    /// The browser's decoder failed, and the next one may behave differently.
    pub fn decoder_restarted(&mut self) {
        self.held = 0;
        self.pause_before = self.next + PAUSE_AFTER;
    }

    /// Until when another frame would only have to wait; 0 if it would not. That is when nothing gets through, or when the
    /// browser has more frames than it can decode right now. Those that still wait for an earlier one to arrive do not count.
    pub fn busy_until(&self) -> u64 {
        let complete = self.on_the_way.keys().next().map_or(self.next, |s| *s);
        if complete.saturating_sub(self.decoded) > self.held + UNDECODED {
            self.sent.back().map_or(0, |s| s.0) + self.base() + PAUSE
        } else if self.next == self.pause_before {
            self.sent.back().map_or(0, |s| s.0 + self.base()).max(self.decoded_at) + PAUSE
        } else {
            self.held_back
        }
    }

    /// Frames that the browser's decoder holds back.
    pub fn held(&self) -> u32 {
        self.held
    }

    /// Everything on its way was given up.
    pub fn abandoned(&mut self, now: u64) {
        self.on_the_way.clear();
        self.held_back = 0;
        self.decoded = self.next;
        self.restarting = now + PATIENCE;
        // Usually the bitrate was lowered already, and only the queue from before that is in the way.
        self.lower(now, HOPELESS, 0, 2);
        self.arrivals.clear();
    }

    fn base(&self) -> u64 {
        self.round_trips.iter().map(|f| f.1).min().unwrap_or(0)
    }

    /// Go below the `speed` of the link, so that the queue empties. If the bitrate is below already, only time helps. The
    /// speed may be measured wrong, so one step divides the bitrate by `most` at most.
    fn lower(&mut self, now: u64, queue: u64, speed: u64, most: u64) {
        let measured = self.speed();
        if measured * 8 / 10 < self.target {
            self.ceiling = Some((measured, now));
            self.normal = START.min(self.most);
        } else {
            self.normal = self.normal.max(self.target);
        }
        self.target = (speed * 8 / 10).clamp(self.target / most, self.target).max(MIN);
        self.settled = now + SPAN;
        self.queue = queue;
        self.raised = self.settled;
    }

    fn raise(&mut self, now: u64) {
        self.raised = now;
        // Back to normal quickly, whatever the picture needs now: the next one may need more.
        let normal = self.ceiling.map_or(self.normal, |(speed, _)| self.normal.min(speed * 85 / 100));
        if self.target < normal {
            self.target = (self.target * 3 / 2).min(normal);
            return;
        }
        // A picture that does not need the present bitrate says nothing about whether the link could carry more.
        let used = self.sent.iter().map(|s| s.1).sum::<u64>() * 8 * 1000 / (SPAN / MS);
        if used < self.target * 7 / 10 {
            return;
        }
        // Careful around the speed that was too much before. Well past it, the link has become faster.
        let near = self
            .ceiling
            .is_some_and(|(speed, at)| at + CEILING_AGE > now && self.target < speed * 110 / 100);
        self.target = (self.target * if near { 101 } else { 108 } / 100).min(self.most);
        if self.ceiling.is_some_and(|(speed, _)| self.target > speed * 110 / 100) {
            self.ceiling = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: u64 = 1_000_000_000 / 60;

    /// A link that sends one byte after the other, with an endless queue in front.
    struct Link {
        speed: fn(second: f64) -> u64,
        round_trip: u64,
        /// Every so many frames, one arrives this much later.
        lossy: Option<(u32, u64)>,
        /// Bitrate the picture would need for full quality.
        demand: u64,
        /// Bytes that a frame has at least, however low the bitrate.
        least: u64,
        /// What the viewer wants.
        most: u64,
    }

    impl Default for Link {
        fn default() -> Self {
            Self {
                speed: |_| 500_000_000,
                round_trip: MS,
                lossy: None,
                demand: MAX,
                least: 0,
                most: MAX,
            }
        }
    }

    /// Outcome of each second: average target, and the longest delay beyond the round trip.
    fn play(link: Link, seconds: u64) -> Vec<(u64, u64)> {
        let mut rate = Rate::new(link.most);
        let mut arriving: BTreeMap<(u64, u32), ()> = BTreeMap::new();
        let (mut free_at, mut paid) = (0, 0);
        let mut result = vec![];
        let (mut targets, mut worst) = (0, 0);
        let mut started_over = false;
        let mut sequence = 0;
        for number in 0..(seconds * 60) as u32 {
            // Starts late, because time zero is special to nobody and should stay that way.
            let now = 5_000 * MS + number as u64 * FRAME;
            while let Some(((at, arrived), ())) = arriving.pop_first() {
                if at > now {
                    arriving.insert((at, arrived), ());
                    break;
                }
                rate.arrived(at, arrived);
                rate.decoded(at, arrived);
            }
            if rate.hopeless(now) {
                rate.abandoned(now);
                arriving.clear();
                free_at = now;
                assert!(!started_over || number > 300, "gave up twice in a row");
                started_over = true;
            }
            targets += rate.target();
            if number % 60 == 59 {
                result.push((targets / 60, worst / MS));
                (targets, worst) = (0, 0);
            }
            // As the pipeline does: a frame over its share of the bitrate makes the next one wait.
            if now + FRAME < paid || now < rate.busy_until() {
                continue;
            }
            let bytes = (rate.target().min(link.demand) / 8 / 60).max(link.least);
            paid = now.max(paid) + (bytes * 8 * 1_000_000_000 / (rate.target() * 11 / 10)).max(FRAME * 15 / 16);
            rate.sent(now, sequence, bytes as usize, link.round_trip);
            free_at = free_at.max(now);
            let mut left = bytes * 8 * 1000; // thousandths of a bit, so that a step of a microsecond counts
            while left > 0 {
                let speed = (link.speed)((free_at - 5_000 * MS) as f64 / 1e9);
                let step = (left * 1_000_000 / speed).clamp(1_000, MS / 10);
                left = left.saturating_sub(speed * step / 1_000_000);
                free_at += step;
            }
            let late = link.lossy.map_or(0, |(every, by)| if sequence % every == 0 { by } else { 0 });
            arriving.insert((free_at + link.round_trip + late, sequence), ());
            sequence += 1;
            worst = worst.max(free_at - now);
        }
        result
    }

    #[test]
    fn settles_below_a_slow_link() {
        for megabits in [3, 8, 15] {
            let speed: fn(f64) -> u64 = match megabits {
                3 => |_| 3_000_000,
                8 => |_| 8_000_000,
                _ => |_| 15_000_000,
            };
            let seconds = play(
                Link {
                    speed,
                    round_trip: 10 * MS,
                    ..Link::default()
                },
                20,
            );
            for (target, delay) in &seconds[6..] {
                assert!(*target > megabits * 600_000, "wastes the {megabits} Mbps link: {seconds:?}");
                assert!(
                    *target < megabits * 1_050_000 && *delay < 100,
                    "overfills the {megabits} Mbps link: {seconds:?}"
                );
            }
        }
    }

    #[test]
    fn large_frames_are_not_a_queue() {
        // Each frame takes 67 ms on this link, whatever the bitrate.
        let link = Link {
            speed: |_| 20_000_000,
            round_trip: 6 * MS,
            least: 166_000,
            ..Link::default()
        };
        let seconds = play(link, 20);
        for (target, delay) in &seconds[6..] {
            assert!((12_000_000..21_000_000).contains(target) && *delay < 200, "{seconds:?}");
        }
    }

    #[test]
    fn uses_a_fast_link_fully() {
        let seconds = play(Link { ..Link::default() }, 10);
        assert_eq!(seconds[9].0, MAX, "{seconds:?}");
    }

    #[test]
    fn stays_below_what_the_viewer_wants() {
        let link = Link {
            most: 5_000_000,
            ..Link::default()
        };
        assert!(play(link, 10).iter().all(|s| s.0 == 5_000_000));
        assert_eq!([Rate::new(0).target(), Rate::new(u64::MAX).target()], [MIN, START]);
    }

    #[test]
    fn ignores_random_loss() {
        // Every sixth frame waits for a packet to be sent again.
        let seconds = play(
            Link {
                round_trip: 80 * MS,
                lossy: Some((6, 100 * MS)),
                ..Link::default()
            },
            10,
        );
        assert!(seconds.windows(2).all(|w| w[1].0 >= w[0].0), "{seconds:?}");
        assert_eq!(seconds[9].0, MAX, "{seconds:?}");
    }

    #[test]
    fn follows_a_link_that_changes() {
        let speed = |second| if (5.0..15.0).contains(&second) { 6_000_000 } else { 60_000_000 };
        let seconds = play(
            Link {
                speed,
                round_trip: 10 * MS,
                ..Link::default()
            },
            45,
        );
        for (target, delay) in &seconds[9..15] {
            // Goes over once, because that is the only way to find the new limit.
            assert!((3_000_000..6_600_000).contains(target) && *delay < 120, "{seconds:?}");
        }
        assert!(seconds[44].0 > 40_000_000, "does not recover: {seconds:?}");
    }

    #[test]
    fn survives_a_drop_with_large_frames() {
        let speed = |second| if second > 5.0 { 8_000_000 } else { 100_000_000 };
        let seconds = play(
            Link {
                speed,
                round_trip: 6 * MS,
                least: 166_000,
                ..Link::default()
            },
            25,
        );
        assert!(seconds[5].1 < 1500, "{seconds:?}");
        for (target, delay) in &seconds[9..] {
            assert!((3_500_000..8_500_000).contains(target) && *delay < 400, "{seconds:?}");
        }
    }

    #[test]
    fn recovers_from_a_pause() {
        // Nothing gets through for 0.15 s, as when a laptop looks for other wireless networks.
        let speed = |second| if (8.0..8.15).contains(&second) { 5_000_000 } else { 300_000_000 };
        let seconds = play(Link { speed, ..Link::default() }, 14);
        assert!(seconds[12].0 > 40_000_000, "{seconds:?}");
    }

    #[test]
    fn short_pauses_leave_no_low_bitrate() {
        // Wireless networks pause for a moment now and then. Most pictures of a desktop need little.
        let short: fn(f64) -> u64 = |second| if second % 3.0 < 0.08 { 1_000 } else { 200_000_000 };
        let long: fn(f64) -> u64 = |second| if second % 3.0 < 0.2 { 1_000 } else { 200_000_000 };
        for (demand, speed) in [500_000, 3_000_000, 12_000_000, MAX].into_iter().flat_map(|d| [(d, short), (d, long)]) {
            let link = Link {
                speed,
                demand,
                round_trip: 3 * MS,
                ..Link::default()
            };
            let seconds = play(link, 30);
            assert!(seconds.iter().all(|s| s.0 >= START * 8 / 10), "needs {demand}: {seconds:?}");
        }
    }

    #[test]
    fn notices_a_slow_decoder() {
        let mut rate = Rate::new(MAX);
        for i in 0..4 {
            rate.sent(5_000 * MS, i, 40_000, MS);
        }
        rate.arrived(5_005 * MS, 1);
        rate.arrived(5_005 * MS, 2);
        rate.arrived(5_005 * MS, 3);
        assert!(rate.busy_until() == 0, "these wait for the first frame, not for the decoder");
        rate.arrived(5_006 * MS, 0);
        assert!(rate.busy_until() > 5_000 * MS);
        rate.decoded(5_007 * MS, 2);
        assert!(rate.busy_until() == 0);
        rate.decoded(5_008 * MS, u32::MAX); // a browser may send anything
        rate.sent(5_010 * MS, 4, 40_000, MS);
        assert!(rate.busy_until() == 0);
    }

    #[test]
    fn learns_what_a_decoder_holds_back() {
        let mut rate = Rate::new(MAX);
        let mut now = 5_000 * MS;
        for i in 0..40 {
            if rate.busy_until() > now {
                now = rate.busy_until(); // the pipeline then sends anyway
            }
            rate.sent(now, i, 40_000, MS);
            rate.arrived(now + 5 * MS, i);
            if i >= 2 {
                rate.decoded(now + 8 * MS, i - 2);
            }
            now += FRAME;
        }
        assert_eq!(rate.held(), 2);
        assert_eq!(rate.busy_until(), 0);
    }

    #[test]
    fn a_slow_decoder_holds_nothing_back() {
        let mut rate = Rate::new(MAX);
        let (mut now, mut done) = (5_000 * MS, 0);
        let mut decoding = VecDeque::new();
        for i in 0..40 {
            // Each frame takes 60 ms, and the first one much longer.
            while decoding.front().is_some_and(|(at, _)| *at <= now.max(rate.busy_until())) {
                let (at, sequence) = decoding.pop_front().unwrap();
                now = now.max(at);
                rate.decoded(at, sequence);
            }
            now = now.max(rate.busy_until());
            rate.sent(now, i, 40_000, MS);
            rate.arrived(now + 5 * MS, i);
            done = done.max(now) + if i == 0 { 300 * MS } else { 60 * MS };
            decoding.push_back((done, i));
            now += FRAME;
        }
        assert_eq!(rate.held(), 0);
    }

    #[test]
    fn does_not_climb_on_an_easy_picture() {
        let seconds = play(
            Link {
                demand: 2_000_000,
                ..Link::default()
            },
            10,
        );
        assert!(seconds.iter().all(|s| s.0 == START), "{seconds:?}");
    }

    #[test]
    fn a_long_pause_is_soon_forgotten() {
        let speed = |second| if (8.0..8.35).contains(&second) { 1_000 } else { 200_000_000 };
        let seconds = play(Link { speed, ..Link::default() }, 14);
        assert!(seconds[8].0 < MAX && seconds[10].0 == MAX, "{seconds:?}");
    }

    #[test]
    fn comes_back_with_an_easy_picture() {
        // Slow for a while, and then too little is sent to tell how fast it is again.
        let link = Link {
            speed: |second| if (2.0..4.0).contains(&second) { 1_000_000 } else { 200_000_000 },
            demand: 2_000_000,
            ..Link::default()
        };
        let seconds = play(link, 40);
        assert!(seconds[3].0 < 5_000_000, "{seconds:?}");
        assert!(seconds[39].0 > 10_000_000, "{seconds:?}");
    }

    #[test]
    fn lowers_when_nothing_arrives() {
        let mut rate = Rate::new(MAX);
        for i in 0..30 {
            rate.sent(5_000 * MS + i as u64 * FRAME, i, 40_000, 5 * MS);
        }
        assert!(rate.target() < START);
        assert!(rate.busy_until() > 5_000 * MS + 29 * FRAME, "more would only have to wait");
        rate.arrived(5_600 * MS, 0);
        assert_eq!(rate.busy_until(), 0);
        // A picture that stood still is not a silent link.
        let mut rate = Rate::new(MAX);
        for i in 0..10 {
            let now = 5_000 * MS + i as u64 * 2_000 * MS;
            rate.sent(now, i, 40_000, 5 * MS);
            rate.arrived(now + 5 * MS, i);
        }
        assert_eq!(rate.target(), START);
    }
}
