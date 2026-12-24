use super::*;

const A: Area = Area { x: 0, y: 0, w: 1000, h: 500 };

#[test]
fn leaves_only_when_pushed() {
    let mut p = Push::default();
    let s = [Side::Right];
    // Toccare il bordo, o scorrerci sopra, non basta.
    assert_eq!(p.step(&A, &s, 999, 100, 5, 0), None);
    assert_eq!(p.step(&A, &s, 999, 100, 0, 40), None);
    assert_eq!(p.step(&A, &s, 500, 100, 300, 0), None);
    assert_eq!(p.step(&A, &s, 999, 100, 20, 0), None, "si riparte da capo dopo essere andati via");
    assert_eq!(p.step(&A, &s, 999, 100, 20, 0), Some(Side::Right));
    // Un bordo senza vicino non porta da nessuna parte.
    assert_eq!(p.step(&A, &s, 0, 100, -500, 0), None);
    assert_eq!(p.step(&A, &[Side::Left, Side::Up], 0, 0, -30, -90), Some(Side::Up));
}

#[test]
fn enters_at_the_same_height() {
    assert_eq!(A.on(Side::Left, 0.5), (2, 249));
    assert_eq!(A.on(Side::Right, 2.0), (997, 499));
    assert_eq!(A.on(Side::Down, f32::NAN), (499, 497));
    assert!((A.along(Side::Left, 0, 250) - 0.5).abs() < 0.01);
    assert_eq!(Side::Left.opposite(), Side::Right);
}

#[test]
fn key_codes_go_and_come_back() {
    let mut seen = std::collections::HashSet::new();
    for k in 1..248 {
        if let Some((s, e)) = keys::to_scan(k) {
            assert_eq!(keys::from_scan(s, e), Some(k), "tasto {k}");
            assert!(seen.insert((s, e)), "doppione {k}");
        }
    }
    assert!(seen.len() > 110);
    // Quelli che si sbagliano di solito.
    assert_eq!(keys::to_scan(30), Some((0x1E, false)));
    assert_eq!(keys::to_scan(105), Some((0x4B, true)));
    assert_eq!(keys::to_scan(75), Some((0x4B, false)));
}

#[test]
fn settings_refuse_the_same_pc_twice() {
    let s: Settings = serde_json::from_str(r#"{"on":true,"sides":{"left":"BANCO-1","right":"banco-1"}}"#).unwrap();
    assert!(save(s).is_err());
    let e: Ev = serde_json::from_str(r#"{"t":"key","k":30,"down":true}"#).unwrap();
    assert_eq!(e, Ev::Key { k: 30, down: true });
}
