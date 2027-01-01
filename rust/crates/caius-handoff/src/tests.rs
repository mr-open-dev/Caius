use super::*;

fn work() -> Ledger {
    let mut l = Ledger::default();
    l.note(Event::User { text: "Add dark mode to the settings page".into() });
    l.note(Event::Plan {
        steps: vec!["Add a theme setting".into(), "Read it on start".into(), "Test both themes".into()],
    });
    l.note(Event::File { path: "src/theme.rs".into(), change: Change::Added });
    l.note(Event::File { path: "src/theme.rs".into(), change: Change::Edited });
    l.note(Event::Command { line: "cargo test".into(), exit: Some(0), summary: "12 passed".into() });
    l.note(Event::StepDone { index: 0 });
    l
}

fn place() -> Place {
    Place {
        when: "2026-12-29 10:00".into(),
        project: "demo".into(),
        session: "s1".into(),
        model: "test-model".into(),
        ..Default::default()
    }
}

#[test]
fn slow_growth_waits_for_the_share_and_fast_growth_does_not() {
    let mut slow = Watch::default();
    let mut at = None;
    for i in 1..=100 {
        if let Signal::Write { .. } = slow.observe(Limit::Context, f64::from(i) * 1000.0, 100_000.0) {
            at = Some(i);
            break;
        }
    }
    assert_eq!(at, Some(90));
    let mut fast = Watch::default();
    let mut said = vec![];
    for used in [20_000.0, 42_000.0, 64_000.0, 85_000.0] {
        said.push(fast.observe(Limit::Context, used, 100_000.0));
    }
    assert!(matches!(said[2], Signal::Prepare { .. }), "{said:?}");
    assert!(matches!(&said[3], Signal::Write { why, .. } if why.contains("may not fit")), "{said:?}");
}

#[test]
fn the_file_is_asked_for_once_until_the_danger_is_over() {
    let mut w = Watch::default();
    assert!(matches!(w.observe(Limit::Context, 95.0, 100.0), Signal::Write { .. }));
    assert_eq!(w.observe(Limit::Context, 96.0, 100.0), Signal::Calm);
    assert_eq!(w.observe(Limit::Context, 20.0, 100.0), Signal::Calm, "after compaction");
    assert!(matches!(w.observe(Limit::Context, 93.0, 100.0), Signal::Write { .. }));
}

#[test]
fn a_used_up_plan_triggers_but_a_short_wait_does_not() {
    let mut w = Watch::default();
    assert_eq!(w.refused("rate_limited", "Too many requests", Some(20)), Signal::Calm);
    assert!(
        matches!(w.refused("rate_limited", "You have reached your usage limit", Some(9000)), Signal::Write { limit: Limit::Quota, why, .. } if why.contains("3 hours"))
    );
    let mut w = Watch::default();
    assert!(matches!(w.refused("rate_limited", "slow down", Some(4000)), Signal::Write { .. }));
    let mut w = Watch::default();
    assert!(matches!(
        w.refused("context_too_long", "prompt is too long", None),
        Signal::Write { limit: Limit::Context, .. }
    ));
    assert_eq!(Watch::default().refused("network", "connection reset", None), Signal::Calm);
}

#[test]
fn provider_headers_are_understood() {
    let mut w = Watch::default();
    let h = [("Anthropic-RateLimit-Unified-5h-Utilization", "0.94")];
    assert!(matches!(w.headers(h), Signal::Write { limit: Limit::Quota, .. }));
    let mut w = Watch::default();
    let h = [("x-ratelimit-remaining-requests-day", "4"), ("x-ratelimit-limit-requests-day", "100")];
    assert!(matches!(w.headers(h), Signal::Write { .. }));
    // Limits per minute refill by themselves.
    let h = [("anthropic-ratelimit-tokens-remaining", "0"), ("anthropic-ratelimit-tokens-limit", "40000")];
    assert_eq!(Watch::default().headers(h), Signal::Calm);
    assert_eq!(Watch::default().observe(Limit::Cost, f64::NAN, 1.0), Signal::Calm);
}

#[test]
fn the_document_holds_facts_and_says_when_a_check_is_old() {
    let mut l = work();
    let d = l.document(&place(), "90% of the context window is used.");
    assert!(d.contains("> Add dark mode to the settings page"));
    assert!(d.contains("- [x] Add a theme setting") && d.contains("Working on: Read it on start"));
    assert!(d.contains("`src/theme.rs` (added, 2 times)"));
    assert!(d.contains("`cargo test` passed: 12 passed\n") && !d.contains("**Old:**"));
    assert!(d.contains("1. Read it on start\n2. Test both themes"));
    l.note(Event::File { path: "src/main.rs".into(), change: Change::Edited });
    let d = l.document(&place(), "x");
    assert!(d.contains("**Old:** files changed after this run") && d.contains("Run `cargo test` again"));
    l.note(Event::Command { line: "cargo test".into(), exit: Some(101), summary: "theme::reads FAILED".into() });
    let d = l.document(&place(), "x");
    assert!(d.contains("1. Fix what makes `cargo test` fail (exit 101): theme::reads FAILED"));
    assert!(!d.contains("12 passed"), "an older result of the same command is gone");
}

#[test]
fn keys_never_reach_the_file() {
    let mut l = work();
    l.note(Event::User { text: "use sk-ant-REDACTED and password: hunter2222x".into() });
    l.note(Event::Command {
        line: "curl -H 'Authorization: Bearer abc123def456ghi' https://me:pa55word@example.com/x".into(),
        exit: Some(1),
        summary: "API_KEY=9f8e7d6c5b4a".into(),
    });
    let d = l.document(&place(), "x");
    for s in ["sk-ant-REDACTED", "hunter2222x", "abc123def456ghi", "pa55word", "9f8e7d6c5b4a"] {
        assert!(!d.contains(s), "{s} leaked:\n{d}");
    }
    assert!(d.contains("@example.com/x"));
    let code = "let token = next_token(input); // password field\n";
    assert_eq!(hide(code), code, "ordinary code stays readable");
    assert_eq!(hide("a\n-----BEGIN PRIVATE KEY-----\nMIIB\n-----END PRIVATE KEY-----\nb"), "a\n[hidden secret]\nb");
}

#[test]
fn saving_keeps_what_others_wrote() {
    let d = std::env::temp_dir().join(format!("caius-handoff-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join(FILE), "# My own notes\n").unwrap();
    let doc = work().document(&place(), "x");
    save(&d, &doc, "s1", "one").unwrap();
    assert_eq!(std::fs::read_to_string(d.join("HANDOFF.one.md")).unwrap(), "# My own notes\n");
    save(&d, &doc, "s1", "two").unwrap();
    assert!(!d.join("HANDOFF.two.md").exists(), "the same session replaces its own file");
    save(&d, &doc.replace("session=s1", "session=s2"), "s2", "three").unwrap();
    assert!(d.join("HANDOFF.three.md").exists());
    assert!(resume(&d).unwrap().contains("Add dark mode"));
    assert!(!d.join(".HANDOFF.md.new").exists());
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn work_without_a_plan_is_not_called_done() {
    let mut l = Ledger::default();
    l.note(Event::User { text: "Rename add to sum".into() });
    let d = l.document(&place(), "x");
    assert!(
        d.contains("1. Go on with the latest request") && !d.contains("Everything that was planned is done"),
        "{d}"
    );
}
