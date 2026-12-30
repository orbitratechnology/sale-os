//! Keyboard-wedge scan detection (E07-T01, BAR-002, BAR-007).
//!
//! USB HID scanners in keyboard mode "type" a barcode far faster than a person, a few
//! milliseconds per key, usually followed by a configured suffix (Enter or Tab). The detector
//! tells such bursts apart from typing by timing alone. It never de-duplicates by value or time:
//! two identical scans 50 ms apart are two scans (BAR-007). Duplicate *delivery* of the same
//! scan is handled by `pos-application` with the scan event id.
//!
//! **Stalls.** Key events can be delayed by tens of milliseconds when the machine is busy.
//! Splitting a burst at such a stall is dangerous: the fast remainder would be emitted as a
//! *truncated* barcode, which may match a different product. So a short stall inside a burst
//! that has so far arrived at scanner speed is absorbed. The whole burst must still average
//! scanner speed to count as a scan.
//!
//! **Slow scanners** (older cordless and Bluetooth units at 40–120 ms per character, E21-T03)
//! are recognised by *regular* timing rather than speed: a scanner's keys arrive at a near
//! constant rate, a person's do not. This needs a suffix (the suffix proves the burst ended on
//! purpose) and at least `slow_min_length` characters.
//!
//! **Short codes** (1–3 character internal codes) count as scans when a suffix ends them at
//! scanner speed; without a suffix `min_length` still applies, because silence alone cannot tell
//! a short code from a stray key press.
//!
//! Pure and timer-free: times come in as integers (milliseconds), so tests give them.

/// ASCII GS: the GS1 FNC1 separator. Wedge scanners type it as Ctrl+].
pub const GS: char = '\u{1d}';

/// The key a scanner sends after the code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Suffix {
    #[default]
    Enter,
    Tab,
    /// The end of a scan is found by silence.
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Config {
    /// Largest *average* gap between keys of a scan. Human typing is far slower.
    pub max_inter_key_ms: i64,
    /// Longest single delay absorbed inside a fast burst (event-delivery jitter).
    pub max_stall_ms: i64,
    /// How many stalls one scan may contain.
    pub max_stalls: usize,
    /// Shortest code accepted as a scan when no suffix ends it (silence or a gap does).
    pub min_length: usize,
    /// Shortest code accepted when the configured suffix ends it at scanner speed.
    pub min_length_with_suffix: usize,
    /// Largest average gap for a *regular-timing* scan (slow scanners). 0 turns slow-scanner
    /// recognition off. Only used with a suffix.
    pub slow_max_inter_key_ms: i64,
    /// Shortest code a slow scan may have: short bursts are too few keys to judge rhythm.
    pub slow_min_length: usize,
    pub suffix: Suffix,
    /// Without a suffix: the silence that ends a scan. Must exceed `max_stall_ms`; presenting
    /// the next item always takes longer than this.
    pub idle_timeout_ms: i64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            max_inter_key_ms: 35,
            max_stall_ms: 150,
            max_stalls: 2,
            min_length: 4,
            min_length_with_suffix: 2,
            slow_max_inter_key_ms: 120,
            slow_min_length: 6,
            suffix: Suffix::Enter,
            idle_timeout_ms: 200,
        }
    }
}

/// How the end of a scan was recognised.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    Suffix,
    Gap,
    Idle,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scan {
    pub raw: String,
    pub end: End,
    pub duration_ms: i64,
    /// Recognised by its regular rhythm, not its speed (a slow scanner).
    pub slow: bool,
}

/// Something that looked like a scanner but was not delivered as a scan, so the till can explain
/// it instead of failing silently.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Diagnostic {
    /// A long burst at scanner speed ended without the configured suffix.
    MissingSuffix,
    /// A scan stalled too long part-way and its remainder then ended with the suffix: it was
    /// dropped (and the suffix setting is right after all). Scan the item again.
    Interrupted,
}

/// One key press, reduced to what matters here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Enter,
    Tab,
    /// Shift, Caps Lock, AltGr: part of typing a character.
    Modifier,
    /// Arrows, function keys, Backspace…: a person is at the keyboard.
    Other,
}

/// What a key press turned out to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Part of a possible scan.
    Buffered,
    /// The end of a scan.
    Scan,
    /// The end of a scan that stalled too long and was dropped.
    Dropped,
    /// Not scan input.
    Ignored,
}

/// What a key press or a silence produced.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Found {
    pub scan: Option<Scan>,
    pub diagnostic: Option<Diagnostic>,
}

/// A short code must start this long after any discarded burst (see `discarded_at`).
const SHORT_CODE_CLEAN_MS: i64 = 300;

/// After a fast burst breaks on a long stall, characters arriving within this window are the
/// rest of that scan, not a new one: they are dropped with it rather than emitted as a truncated
/// code. A new item cannot be presented to the scanner this quickly after a stall and still be a
/// separate read without a terminator in between.
const RESUME_WINDOW_MS: i64 = 1000;

#[derive(Debug, Default)]
pub struct Detector {
    config: Config,
    buffer: String,
    /// Characters in `buffer`.
    len: usize,
    first_at: i64,
    last_at: i64,
    stalls: usize,
    /// Gaps between consecutive characters of the current burst.
    gaps: Vec<i64>,
    /// When a non-empty burst was last thrown away. A short code right after that is probably
    /// the *remainder* of an interrupted scan, which could match a different product.
    discarded_at: Option<i64>,
    /// The current burst continues one that broke on a stall: it must not be emitted.
    broken: bool,
    /// The current burst absorbed a stall while it was typing at scanner speed.
    judged_fast: bool,
}

impl Detector {
    pub fn new(config: Config) -> Self {
        Self {
            config,
            ..Self::default()
        }
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    /// Characters of a possible scan are buffered.
    pub fn pending(&self) -> bool {
        self.len > 0
    }

    /// How many characters are buffered.
    pub fn pending_len(&self) -> usize {
        self.len
    }

    /// More keys at a scanner's speed than a person's fingers manage.
    pub fn rushes(&self) -> bool {
        self.len >= 4 && self.is_fast_so_far()
    }

    /// Feeds one key press at `at` milliseconds.
    pub fn key(&mut self, key: Key, at: i64) -> (Verdict, Found) {
        let mut found = Found::default();
        let verdict = match key {
            Key::Char(c) => {
                self.character(c, at, &mut found);
                Verdict::Buffered
            }
            Key::Modifier => Verdict::Ignored,
            Key::Enter if self.config.suffix == Suffix::Enter => self.suffix(at, &mut found),
            Key::Tab if self.config.suffix == Suffix::Tab => self.suffix(at, &mut found),
            Key::Enter | Key::Tab | Key::Other => {
                self.reset(true);
                Verdict::Ignored
            }
        };
        (verdict, found)
    }

    /// Without a suffix: call after `idle_timeout_ms` of silence.
    pub fn idle(&mut self, at: i64) -> Found {
        let mut found = Found::default();
        if self.config.suffix == Suffix::None
            && self.pending()
            && at - self.last_at >= self.config.idle_timeout_ms
        {
            let emitted = self.emit(End::Idle, self.last_at, &mut found);
            self.reset(!emitted);
        }
        found
    }

    /// Forgets a burst in progress (a field or a dialog took the keyboard).
    pub fn clear(&mut self) {
        self.reset(true);
    }

    fn character(&mut self, c: char, at: i64, found: &mut Found) {
        let cfg = self.config;
        if self.pending() {
            let gap = at - self.last_at;
            let stall_fits = gap <= cfg.max_stall_ms && self.stalls < cfg.max_stalls;
            if gap <= cfg.max_inter_key_ms {
                self.gaps.push(gap);
            } else if stall_fits && self.is_fast_so_far() {
                self.stalls += 1;
                self.judged_fast = true;
                self.gaps.push(gap);
            } else if self.may_be_slow_scan(gap) {
                self.gaps.push(gap);
            } else if stall_fits && self.len == 1 {
                // A stall right after the first character: one key gives no speed to judge, so
                // it is absorbed like any stall (the whole burst must still average scanner
                // speed). Otherwise the first character was dropped and the rest delivered as a
                // scan of its own: a truncated code (seen on a Windows runner, 52 ms).
                self.stalls += 1;
                self.gaps.push(gap);
            } else {
                // The burst has ended. Without a suffix the gap is the terminator; with one, an
                // unterminated burst is typing or a partial read: drop it. A scanner-speed burst
                // cut by a stall marks what follows as its remainder, never a scan of its own.
                let stalled_scan = cfg.suffix != Suffix::None
                    && (self.is_fast_so_far() || self.judged_fast)
                    && gap <= RESUME_WINDOW_MS;
                let emitted = if cfg.suffix == Suffix::None {
                    self.emit(End::Gap, self.last_at, found)
                } else {
                    if self.len >= 6 && self.is_fast_so_far() {
                        found.diagnostic = Some(Diagnostic::MissingSuffix);
                    }
                    false
                };
                self.reset(!emitted);
                self.broken = stalled_scan;
            }
        } else if self.broken && at - self.last_at > RESUME_WINDOW_MS {
            self.broken = false;
        }
        if !self.pending() {
            self.first_at = at;
        }
        self.buffer.push(c);
        self.len += 1;
        self.last_at = at;
    }

    fn suffix(&mut self, at: i64, found: &mut Found) -> Verdict {
        if self.broken && self.pending() {
            self.reset(true);
            found.diagnostic = Some(Diagnostic::Interrupted);
            return Verdict::Dropped;
        }
        let gap = at - self.last_at;
        let in_time = gap <= self.config.max_stall_ms.max(self.config.slow_max_inter_key_ms);
        let emitted = self.pending() && in_time && self.emit(End::Suffix, at, found);
        self.reset(!emitted);
        if emitted { Verdict::Scan } else { Verdict::Ignored }
    }

    /// At least two keys, all arriving at scanner speed on average.
    fn is_fast_so_far(&self) -> bool {
        self.len >= 2 && self.average_within(self.config.max_inter_key_ms)
    }

    /// The average gap so far is at most `ms` (compared without dividing).
    fn average_within(&self, ms: i64) -> bool {
        self.last_at - self.first_at <= ms * gaps_between(self.len)
    }

    /// A slow gap may continue a burst that could still be a slow scanner's (suffix needed). A
    /// burst that already absorbed stalls is a fast scanner's and can never be a slow scan, so a
    /// further gap is one stall too many, not slow typing.
    fn may_be_slow_scan(&self, gap: i64) -> bool {
        let slow = self.config.slow_max_inter_key_ms;
        if self.config.suffix == Suffix::None || slow <= 0 || gap > slow || self.stalls > 0 {
            return false;
        }
        self.len == 1 || self.average_within(slow)
    }

    /// `end_at` is the terminator's time (suffix) or the last character's (gap, idle).
    fn emit(&self, end: End, end_at: i64, found: &mut Found) -> bool {
        let cfg = &self.config;
        let by_suffix = end == End::Suffix;
        let keys = self.len + usize::from(end_at > self.last_at);
        let clean_start = self
            .discarded_at
            .is_none_or(|at| self.first_at - at > SHORT_CODE_CLEAN_MS);
        let min_length = if by_suffix && clean_start {
            cfg.min_length_with_suffix
        } else {
            cfg.min_length
        };
        if self.len < min_length || keys < 2 {
            return false;
        }
        let duration = end_at - self.first_at;
        let slow = duration > cfg.max_inter_key_ms * gaps_between(keys);
        if slow {
            let last_gap = (end_at > self.last_at).then_some(end_at - self.last_at);
            let regular = is_regular(self.gaps.iter().copied().chain(last_gap).collect());
            let ok = by_suffix
                && self.len >= cfg.slow_min_length
                && duration <= cfg.slow_max_inter_key_ms * gaps_between(keys)
                && self.stalls == 0
                && regular;
            if !ok {
                return false;
            }
        }
        found.scan = Some(Scan {
            raw: self.buffer.clone(),
            end,
            duration_ms: self.last_at - self.first_at,
            slow,
        });
        true
    }

    /// `discarded`: the burst was thrown away rather than delivered as a scan.
    fn reset(&mut self, discarded: bool) {
        if discarded && self.pending() {
            self.discarded_at = Some(self.last_at);
        }
        self.buffer.clear();
        self.len = 0;
        self.stalls = 0;
        self.gaps.clear();
        self.broken = false;
        self.judged_fast = false;
    }
}

fn gaps_between(keys: usize) -> i64 {
    i64::try_from(keys.saturating_sub(1)).unwrap_or(i64::MAX)
}

/// Scanners type at a near-constant rate: at least 85 % of the gaps sit close to the median.
fn is_regular(mut gaps: Vec<i64>) -> bool {
    if gaps.len() < 3 {
        return false;
    }
    gaps.sort_unstable();
    let median = gaps[gaps.len() / 2];
    if median <= 0 {
        return false;
    }
    let close = gaps
        .iter()
        .filter(|g| **g * 2 >= median && **g * 10 <= median * 18)
        .count();
    close * 100 >= gaps.len() * 85
}

#[cfg(test)]
#[path = "detector_tests.rs"]
mod tests;
