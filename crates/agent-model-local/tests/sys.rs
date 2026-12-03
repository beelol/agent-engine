#[cfg(target_os = "macos")]
use agent_model_local::sys::read;
use agent_model_local::sys::{disk_free, fixture, parse_meminfo, parse_psi, Pressure, GIB};

#[test]
fn linux_meminfo_is_read_in_bytes() {
    let text = "MemTotal:       32658040 kB\nMemFree:         1200000 kB\nMemAvailable:   20123456 kB\nBuffers:          100000 kB\n";
    let (total, available) = parse_meminfo(text).unwrap();
    assert_eq!(total, 32658040 * 1024);
    assert_eq!(available, 20123456 * 1024);
    assert!(
        parse_meminfo("MemTotal: 1 kB\n").is_err(),
        "a missing MemAvailable is an error, not zero"
    );
}

#[test]
fn linux_pressure_levels() {
    assert_eq!(parse_psi("some avg10=0.00 avg60=0.00 avg300=0.00 total=0\nfull avg10=0.00 avg60=0.00 avg300=0.00 total=0\n"), Pressure::Normal);
    assert_eq!(parse_psi("some avg10=7.50 avg60=1.00 avg300=0.10 total=9\nfull avg10=1.00 avg60=0.00 avg300=0.00 total=1\n"), Pressure::Warn);
    assert_eq!(parse_psi("some avg10=40.00 avg60=9.00 avg300=1.00 total=9\nfull avg10=12.00 avg60=2.00 avg300=0.00 total=1\n"), Pressure::Critical);
    assert_eq!(parse_psi(""), Pressure::Unknown);
}

#[test]
fn a_fixture_describes_another_machine() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("mem.json");
    std::fs::write(
        &f,
        r#"{"total": 34359738368, "available": 17179869184, "pressure": "warn"}"#,
    )
    .unwrap();
    let m = fixture(&f).unwrap();
    assert_eq!(
        (m.total, m.available, m.pressure),
        (32 * GIB, 16 * GIB, Pressure::Warn)
    );

    // Pressure is read as the system names it; a name it does not use is unknown, none is normal.
    let pressure_of = |text: &str| {
        std::fs::write(&f, text).unwrap();
        fixture(&f).map(|machine| machine.pressure)
    };
    assert_eq!(
        pressure_of(r#"{"total": 2, "available": 1, "pressure": "critical"}"#).unwrap(),
        Pressure::Critical
    );
    assert_eq!(
        pressure_of(r#"{"total": 2, "available": 1, "pressure": "odd"}"#).unwrap(),
        Pressure::Unknown
    );
    assert_eq!(
        pressure_of(r#"{"total": 2, "available": 1, "level": 60}"#).unwrap(),
        Pressure::Normal
    );
    assert_eq!(
        pressure_of(r#"{"available": 1}"#).unwrap_err().to_string(),
        "memory fixture needs total"
    );
    assert_eq!(
        pressure_of(r#"{"total": 2}"#).unwrap_err().to_string(),
        "memory fixture needs available"
    );
    assert!(pressure_of("not json").is_err());
    assert!(fixture(&dir.path().join("missing.json")).is_err());
}

#[cfg(target_os = "macos")]
#[test]
fn macos_numbers_match_the_systems_own_tools() {
    let run = |cmd: &str, args: &[&str]| {
        String::from_utf8(
            std::process::Command::new(cmd)
                .args(args)
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap()
    };
    let before = read().unwrap();
    let vm = run("/usr/bin/vm_stat", &[]);
    let after = read().unwrap();
    let total: u64 = run("/usr/sbin/sysctl", &["-n", "hw.memsize"])
        .trim()
        .parse()
        .unwrap();
    assert_eq!(before.total, total);
    let page: u64 = vm
        .split("page size of ")
        .nth(1)
        .unwrap()
        .split(' ')
        .next()
        .unwrap()
        .parse()
        .unwrap();
    let pages = |name: &str| -> u64 {
        vm.lines()
            .find(|l| l.starts_with(name))
            .unwrap()
            .split(':')
            .nth(1)
            .unwrap()
            .trim()
            .trim_end_matches('.')
            .parse()
            .unwrap()
    };
    let expected =
        (pages("Pages free") + pages("Pages inactive") + pages("Pages purgeable")) * page;
    // Memory moves between the three readings; our number must sit within 5% of vm_stat's.
    let ours = (before.available + after.available) / 2;
    let diff = ours.abs_diff(expected) as f64 / expected as f64;
    assert!(
        diff < 0.05,
        "available {ours} vs vm_stat {expected} ({:.1}% apart)",
        diff * 100.0
    );
    assert!(before.available < before.total);
    assert_ne!(
        before.pressure,
        Pressure::Unknown,
        "the kernel reports a pressure level"
    );
    assert!(before.level.is_some_and(|l| (0..=100).contains(&l)));
}

#[test]
fn disk_free_is_reported_for_a_path_that_does_not_exist_yet() {
    let dir = tempfile::tempdir().unwrap();
    assert!(disk_free(&dir.path().join("models/not/created")).is_some_and(|b| b > 0));
}
