use super::super::Face;

#[test]
fn looks_up_each_symbol() {
    let font = include_bytes!("../fixtures/fonts/latin.ttf");
    let mut face = Face::parse(font.as_slice(), 50.0).unwrap();
    let mut calls = Vec::new();
    face.load_missing("A😀♩😀", |ch| {
        calls.push(ch);
        None
    });
    assert_eq!(calls, ['♩', '😀']);
}
