use contracts::{AssignmentConfigDto, AssignmentMemberDto, AssignmentSettings, AssignmentTeamDto, TeamMemberDto};

use super::*;

fn cand(id: i64, ratio: i64) -> Candidate {
    Candidate {
        staff_id: id,
        ratio,
        got: 0,
        load: 0,
    }
}

#[test]
fn ratios_two_one_one() {
    let mut c = vec![cand(1, 2), cand(2, 1), cand(3, 1)];
    let mut order = Vec::new();
    for _ in 0..8 {
        let i = pick(&c, None, None).unwrap();
        c[i].got += 1;
        order.push(c[i].staff_id);
    }
    assert_eq!(order, [1, 2, 3, 1, 1, 2, 3, 1]);
    assert_eq!(c.iter().map(|c| c.got).collect::<Vec<_>>(), [4, 2, 2]);
}

#[test]
fn skips_excluded_full_and_zero() {
    let mut c = vec![cand(1, 1), cand(2, 0), cand(3, 1)];
    c[2].load = 5;
    assert_eq!(pick(&c, None, Some(5)), Some(0));
    assert_eq!(pick(&c, Some(1), Some(5)), None);
    assert_eq!(pick(&c, Some(1), None), Some(2));
}

#[test]
fn window_wraps_midnight() {
    let at = |h: u32, m: u32| {
        vietnam()
            .with_ymd_and_hms(2026, 12, 18, h, m, 0)
            .single()
            .unwrap()
            .with_timezone(&Utc)
    };
    assert!(in_window(at(7, 0), 7 * 60, 23 * 60 + 55));
    assert!(!in_window(at(23, 55), 7 * 60, 23 * 60 + 55));
    assert!(in_window(at(1, 0), 22 * 60, 6 * 60));
    assert!(!in_window(at(12, 0), 22 * 60, 6 * 60));
    assert_eq!(day_start(at(0, 30)), at(0, 0));
}

fn setup(mode: &str) -> (AssignmentSettings, Vec<AssignmentConfigDto>) {
    let s = AssignmentSettings {
        enabled: true,
        mode: mode.into(),
        ..Default::default()
    };
    let member = |id, leader| AssignmentMemberDto {
        staff_id: id,
        member: true,
        leader,
        ratio: Some(1),
        paused: false,
        since: None,
        days_off: Vec::new(),
    };
    let configs = vec![AssignmentConfigDto {
        id: Some(1),
        mode: mode.into(),
        name: "A".into(),
        channels: vec!["a".into()],
        transfer_enabled: true,
        transfer_staff: vec![10, 11],
        members: vec![member(10, false), member(11, false), member(12, true)],
        teams: vec![AssignmentTeamDto {
            id: Some(5),
            name: "T".into(),
            ratio: Some(1),
            members: vec![
                TeamMemberDto {
                    staff_id: 10,
                    leader: false,
                },
                TeamMemberDto {
                    staff_id: 12,
                    leader: true,
                },
            ],
        }],
        shifts: Vec::new(),
    }];
    (s, configs)
}

#[test]
fn who_sees_what() {
    let all = ["a".to_string(), "b".to_string()];
    let (mut s, configs) = setup("staff");
    // Member: own conversations, and page b, which is in no configuration.
    let v = visibility_with(&s, &configs, 10, false, &all);
    assert_eq!(v.channels, ["b"]);
    assert!(v.sees("a", Some(10), None) && !v.sees("a", Some(11), None) && !v.sees("a", None, None));
    // Leader: the whole configuration.
    assert_eq!(visibility_with(&s, &configs, 12, false, &all).channels, ["a", "b"]);
    // Not in the list.
    assert_eq!(visibility_with(&s, &configs, 99, false, &all).channels, ["b"]);
    s.staff.outsiders_see_all = true;
    assert_eq!(visibility_with(&s, &configs, 99, false, &all).channels, ["a", "b"]);
    s.staff.unconfigured_visible = false;
    assert!(visibility_with(&s, &configs, 10, false, &all).channels.is_empty());
    assert!(visibility_with(&s, &configs, 10, true, &all).all);
    s.enabled = false;
    assert!(visibility_with(&s, &configs, 10, false, &all).all);

    let (s, configs) = setup("team");
    let v = visibility_with(&s, &configs, 10, false, &all);
    assert_eq!(
        (v.channels.as_slice(), v.teams.as_slice()),
        (&[] as &[String], &[5i64][..])
    );
    assert!(v.sees("a", None, Some(5)));
    assert_eq!(visibility_with(&s, &configs, 12, false, &all).channels, ["a"]);
}

#[test]
fn who_may_assign() {
    let (s, configs) = setup("staff");
    assert_eq!(power_with(&s, &configs, 1, true, "a", None), Power::Any);
    assert_eq!(power_with(&s, &configs, 12, false, "a", None), Power::Any);
    assert_eq!(
        power_with(&s, &configs, 10, false, "a", Some(10)),
        Power::Transfer(vec![11])
    );
    assert_eq!(power_with(&s, &configs, 10, false, "a", Some(11)), Power::Nothing);
    assert_eq!(power_with(&s, &configs, 12, false, "b", None), Power::Nothing);
}

#[test]
fn who_sees_the_statistics() {
    let (mut s, configs) = setup("staff");
    // The right: every page, the list of every configuration in use.
    let all = stats_scope_with(&s, &configs, 1, true).unwrap();
    assert_eq!((all.channels, all.staff, all.teams), (None, vec![10, 11, 12], vec![5]));
    // A leader: the pages of their configuration.
    let leader = stats_scope_with(&s, &configs, 12, false).unwrap();
    assert_eq!(leader.channels, Some(vec!["a".to_string()]));
    // A member is not shown them, and nobody without the right while the split is off.
    assert_eq!(stats_scope_with(&s, &configs, 10, false), None);
    s.enabled = false;
    assert_eq!(stats_scope_with(&s, &configs, 12, false), None);
    assert!(stats_scope_with(&s, &configs, 1, true).is_some());
    // Configurations of another mode are left out.
    s.enabled = true;
    s.mode = "manual".into();
    assert_eq!(stats_scope_with(&s, &configs, 12, false), None);
    assert!(stats_scope_with(&s, &configs, 1, true).unwrap().staff.is_empty());
}
