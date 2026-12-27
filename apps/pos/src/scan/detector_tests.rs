use super::*;

/// A key and the gap before it.
type Keys = Vec<(Key, i64)>;

const SUFFIXES: [Suffix; 3] = [Suffix::Enter, Suffix::Tab, Suffix::None];

struct Run {
    scans: Vec<Scan>,
    diagnostics: Vec<Diagnostic>,
    verdicts: Vec<Verdict>,
}

impl Run {
    fn codes(&self) -> Vec<&str> {
        self.scans.iter().map(|s| s.raw.as_str()).collect()
    }
}

fn run_with(config: Config, keys: Keys) -> Run {
    let mut d = Detector::new(config);
    let mut run = Run {
        scans: vec![],
        diagnostics: vec![],
        verdicts: vec![],
    };
    let mut t = 1000;
    for (k, gap) in keys {
        t += gap;
        let (v, f) = d.key(k, t);
        run.verdicts.push(v);
        run.scans.extend(f.scan);
        run.diagnostics.extend(f.diagnostic);
    }
    run.scans.extend(d.idle(t + config.idle_timeout_ms).scan);
    run
}

fn with(suffix: Suffix) -> Config {
    Config {
        suffix,
        ..Config::default()
    }
}

fn run(suffix: Suffix, keys: Keys) -> Run {
    run_with(with(suffix), keys)
}

fn suffix_key(suffix: Suffix) -> Option<Key> {
    match suffix {
        Suffix::Enter => Some(Key::Enter),
        Suffix::Tab => Some(Key::Tab),
        Suffix::None => None,
    }
}

fn chars(code: &str, gap_before: i64, per_key: i64) -> Keys {
    code.chars()
        .enumerate()
        .map(|(i, c)| (Key::Char(c), if i == 0 { gap_before } else { per_key }))
        .collect()
}

/// A scanner burst: characters every `per_key` ms, then the suffix.
fn burst(code: &str, per_key: i64, suffix: Suffix, gap_before: i64) -> Keys {
    let mut keys = chars(code, gap_before, per_key);
    keys.extend(suffix_key(suffix).map(|k| (k, per_key)));
    keys
}

/// 50 ms between scans with a suffix; with none, silence ends a scan.
fn gap_between(suffix: Suffix) -> i64 {
    if suffix == Suffix::None { 250 } else { 50 }
}

fn typed(keys: &[(char, i64)]) -> Keys {
    keys.iter()
        .map(|(c, g)| (if *c == '\n' { Key::Enter } else { Key::Char(*c) }, *g))
        .collect()
}

#[test]
fn twenty_scans_at_5_ms_per_key_none_merged_or_dropped() {
    let codes: Vec<String> = (0..20).map(|i| format!("50123456789{i:02}")).collect();
    for s in SUFFIXES {
        let keys = codes
            .iter()
            .flat_map(|c| burst(c, 5, s, gap_between(s)))
            .collect();
        assert_eq!(run(s, keys).codes(), codes, "{s:?}");
    }
}

#[test]
fn identical_rapid_repeat_scans_are_all_kept() {
    for s in SUFFIXES {
        let keys = (0..3)
            .flat_map(|_| burst("012345678905", 4, s, gap_between(s)))
            .collect();
        assert_eq!(run(s, keys).codes(), ["012345678905"; 3], "{s:?}");
    }
}

#[test]
fn a_delivery_stall_mid_scan_does_not_truncate_the_code() {
    for s in SUFFIXES {
        let mut keys = burst("5012345678906", 7, s, 50);
        keys[5].1 = 41;
        assert_eq!(run(s, keys).codes(), ["5012345678906"], "{s:?}");
    }
}

#[test]
fn typing_at_150_ms_per_key_is_not_a_scan() {
    for s in SUFFIXES {
        assert!(run(s, burst("abcdef", 150, s, 0)).scans.is_empty(), "{s:?}");
    }
}

#[test]
fn the_suffix_of_a_scan_is_its_end_but_a_persons_enter_is_not() {
    let scan = run(Suffix::Enter, burst("ABC-1234", 5, Suffix::Enter, 0));
    assert_eq!(scan.verdicts.last(), Some(&Verdict::Scan));
    let human = run(Suffix::Enter, burst("abcd", 150, Suffix::Enter, 0));
    assert_eq!(human.verdicts.last(), Some(&Verdict::Ignored));
}

#[test]
fn short_codes_need_a_suffix_and_a_single_key_is_never_one() {
    let codes = |c: &str| {
        run(Suffix::Enter, burst(c, 5, Suffix::Enter, 0))
            .codes()
            .join(",")
    };
    assert_eq!(codes("A12"), "A12");
    assert_eq!(codes("12"), "12");
    assert_eq!(codes("1"), "");
    assert!(
        run(Suffix::None, burst("A12", 5, Suffix::None, 0))
            .scans
            .is_empty()
    );
}

#[test]
fn a_short_remainder_after_a_discarded_burst_is_never_a_scan() {
    let keys = typed(&[('x', 0), ('y', 150), ('4', 100), ('5', 5), ('\n', 5)]);
    assert!(run(Suffix::Enter, keys).scans.is_empty());
}

#[test]
fn a_long_pause_in_the_middle_leaves_nothing() {
    let keys = typed(&[('1', 0), ('2', 5), ('3', 5), ('4', 200), ('5', 5), ('\n', 5)]);
    assert!(run(Suffix::Enter, keys).scans.is_empty());
}

#[test]
fn a_scan_broken_by_a_long_stall_is_dropped_never_truncated() {
    for s in [Suffix::Enter, Suffix::Tab] {
        let mut keys = chars("501234", 0, 5);
        keys.extend(burst("5678900", 5, s, 200));
        assert!(run(s, keys).scans.is_empty(), "{s:?}");
    }
}

#[test]
fn a_stall_after_the_first_character_keeps_the_code_whole() {
    for s in SUFFIXES {
        for stall in [52, 130] {
            let mut keys = burst("5012345678910", 5, s, 0);
            keys[1].1 = stall;
            assert_eq!(run(s, keys).codes(), ["5012345678910"], "{s:?} {stall} ms");
        }
    }
}

#[test]
fn a_persons_slow_keys_after_a_first_key_are_not_a_scan() {
    let keys = typed(&[('4', 0), ('2', 100), ('7', 90), ('1', 110), ('\n', 80)]);
    assert!(run(Suffix::Enter, keys.clone()).scans.is_empty());
    assert!(run(Suffix::None, keys[..4].to_vec()).scans.is_empty());
}

#[test]
fn too_many_stalls_drop_the_whole_scan() {
    let mut keys = burst("5012345678900", 5, Suffix::Enter, 0);
    for i in [3, 5, 7] {
        keys[i].1 = 100;
    }
    assert!(run(Suffix::Enter, keys).scans.is_empty());
    let mut keys = burst("123456", 5, Suffix::Enter, 0);
    for i in [2, 4] {
        keys[i].1 = 100;
    }
    assert!(run(Suffix::Enter, keys).scans.is_empty());
}

#[test]
fn the_next_clean_scan_after_a_broken_one_is_recognised() {
    let mut keys = chars("501234", 0, 5);
    keys.extend(burst("5678900", 5, Suffix::Enter, 200));
    keys.extend(burst("4006381333931", 5, Suffix::Enter, 300));
    assert_eq!(run(Suffix::Enter, keys).codes(), ["4006381333931"]);
}

#[test]
fn fast_digraphs_separated_by_a_pause_are_not_a_scan() {
    let keys = typed(&[('a', 0), ('b', 30), ('c', 120), ('d', 30), ('\n', 30)]);
    assert!(run(Suffix::Enter, keys).scans.is_empty());
}

#[test]
fn a_scan_right_after_typing_is_recognised() {
    let mut keys = typed(&[('x', 0), ('y', 150)]);
    keys.extend(burst("4006381333931", 5, Suffix::Enter, 150));
    assert_eq!(run(Suffix::Enter, keys).codes(), ["4006381333931"]);
}

#[test]
fn shift_between_characters_does_not_break_a_scan() {
    let keys = vec![
        (Key::Modifier, 0),
        (Key::Char('A'), 3),
        (Key::Modifier, 2),
        (Key::Char('B'), 3),
        (Key::Char('1'), 5),
        (Key::Char('2'), 5),
        (Key::Enter, 5),
    ];
    assert_eq!(run(Suffix::Enter, keys).codes(), ["AB12"]);
}

#[test]
fn navigation_keys_reset_a_pending_burst() {
    let keys = vec![
        (Key::Char('1'), 0),
        (Key::Char('2'), 5),
        (Key::Other, 5),
        (Key::Char('3'), 5),
        (Key::Char('4'), 5),
        (Key::Enter, 5),
    ];
    assert!(run(Suffix::Enter, keys).scans.is_empty());
}

#[test]
fn without_a_suffix_the_last_scan_ends_on_silence() {
    let r = run(Suffix::None, burst("4006381333931", 5, Suffix::None, 0));
    assert_eq!(
        r.scans,
        [Scan {
            raw: "4006381333931".into(),
            end: End::Idle,
            duration_ms: 60,
            slow: false
        }]
    );
}

#[test]
fn a_steady_slow_scanner_is_a_scan_marked_slow() {
    for per_key in [40, 50, 80, 110] {
        let r = run(Suffix::Enter, burst("4006381333931", per_key, Suffix::Enter, 0));
        assert_eq!(r.codes(), ["4006381333931"], "{per_key} ms");
        assert!(r.scans[0].slow);
        assert_eq!(r.verdicts.last(), Some(&Verdict::Scan));
    }
}

#[test]
fn small_jitter_on_a_slow_scanner_is_fine() {
    let mut keys = burst("012345678905", 52, Suffix::Enter, 0);
    for (i, k) in (0_i64..).zip(keys.iter_mut()).skip(1).take(11) {
        k.1 = 50 + (i * 7) % 15;
    }
    assert_eq!(run(Suffix::Enter, keys).codes(), ["012345678905"]);
}

#[test]
fn irregular_typing_at_a_slow_scanners_speed_is_not_a_scan() {
    let gaps = [0, 40, 160, 30, 110, 25, 150, 35, 90];
    let mut keys: Keys = "abcdefghi".chars().map(Key::Char).zip(gaps).collect();
    keys.push((Key::Enter, 60));
    assert!(run(Suffix::Enter, keys).scans.is_empty());
}

#[test]
fn slow_scans_need_length_and_a_suffix_and_can_be_switched_off() {
    let none = |s, keys| assert!(run(s, keys).scans.is_empty());
    none(Suffix::Enter, burst("ABCD", 60, Suffix::Enter, 0));
    none(Suffix::None, burst("4006381333931", 60, Suffix::None, 0));
    let off = Config {
        slow_max_inter_key_ms: 0,
        ..Config::default()
    };
    let r = run_with(off, burst("4006381333931", 60, Suffix::Enter, 60));
    assert!(r.scans.is_empty());
}

#[test]
fn gs_stays_inside_the_scan() {
    let code = "0109501101530003\u{1d}10AB12";
    let r = run(Suffix::Enter, burst(code, 5, Suffix::Enter, 0));
    assert_eq!(r.codes(), [code]);
}

#[test]
fn a_stalled_scan_is_reported_as_interrupted_once_its_remainder_ends() {
    let mut keys = chars("501234", 0, 5);
    keys.extend(burst("5678900", 5, Suffix::Enter, 205));
    let r = run(Suffix::Enter, keys);
    assert_eq!(r.verdicts.last(), Some(&Verdict::Dropped));
    assert!(r.scans.is_empty());
    assert_eq!(r.diagnostics.last(), Some(&Diagnostic::Interrupted));
}

#[test]
fn a_fast_burst_without_the_configured_suffix_is_reported() {
    let mut keys = chars("4006381333931", 0, 5);
    keys.push((Key::Char('9'), 400));
    assert_eq!(run(Suffix::Enter, keys).diagnostics, [Diagnostic::MissingSuffix]);
}
