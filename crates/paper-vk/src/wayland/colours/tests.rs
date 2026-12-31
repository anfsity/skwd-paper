use super::*;

const TV: Option<Colours> = Some(Colours::Picture { full_range: false });
const PC: Option<Colours> = Some(Colours::Picture { full_range: true });
const XR24: Option<Colours> = Some(Colours::Rgb);
const HIDDEN: Option<Colours> = None;
const BT709_TV: Representation = (Coefficients::Bt709, Range::Limited);
const BT709_PC: Representation = (Coefficients::Bt709, Range::Full);
const KWIN: [Representation; 5] = [
    RGB,
    BT709_TV,
    BT709_PC,
    (Coefficients::Bt601, Range::Limited),
    (Coefficients::Bt601, Range::Full),
];

fn steps(supported: &[Representation], commits: &[Option<Colours>]) -> Vec<Step> {
    let mut declared = None;
    commits.iter().map(|&shown| step(&mut declared, supported, shown)).collect()
}

#[test]
fn nv12_rgb_nv12() {
    assert_eq!(
        steps(&KWIN, &[XR24, TV, TV, XR24, XR24, TV]),
        [
            Step::Keep,
            Step::Set(BT709_TV),
            Step::Keep,
            Step::Set(RGB),
            Step::Keep,
            Step::Set(BT709_TV)
        ]
    );
}

#[test]
fn range_change_redeclares() {
    assert_eq!(
        steps(&KWIN, &[TV, PC, PC, TV]),
        [Step::Set(BT709_TV), Step::Set(BT709_PC), Step::Keep, Step::Set(BT709_TV)]
    );
}

#[test]
fn hidden_mirror_waits() {
    assert_eq!(
        steps(&KWIN, &[HIDDEN, HIDDEN, TV, XR24]),
        [Step::Keep, Step::Keep, Step::Set(BT709_TV), Step::Set(RGB)]
    );
}

#[test]
fn rgb_without_identity() {
    assert_eq!(
        steps(&[BT709_TV, BT709_PC], &[XR24, TV, XR24]),
        [Step::Keep, Step::Set(BT709_TV), Step::Unset]
    );
}

#[test]
fn gate_never_neither() {
    let cases: [(&[Representation], Nv12Route); 5] = [
        (&[], Nv12Route::Recode),
        (&[BT709_TV], Nv12Route::Recode),
        (&[RECODED, BT709_TV], Nv12Route::Recode),
        (&[BT709_TV, BT709_PC], Nv12Route::Declare),
        (&KWIN, Nv12Route::Declare),
    ];
    for (supported, expected) in cases {
        assert_eq!(route(supported), expected);
        let declared = [TV, PC].map(|shown| step(&mut None, supported, shown));
        assert!(expected == Nv12Route::Recode || !declared.contains(&Step::Keep), "{expected:?}");
    }
}

#[test]
fn blank_drops_nv12() {
    let cases: [(&[Representation], [Step; 2]); 3] = [
        (&KWIN, [Step::Set(BT709_TV), Step::Set(RGB)]),
        (&[BT709_TV, BT709_PC], [Step::Set(BT709_TV), Step::Unset]),
        (&[], [Step::Keep, Step::Keep]),
    ];
    for (supported, expected) in cases {
        assert_eq!(steps(supported, &[TV, XR24]), expected, "{supported:?}");
    }
}
