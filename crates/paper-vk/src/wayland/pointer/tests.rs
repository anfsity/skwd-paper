use super::pointer_namespace;

#[test]
fn pointer_keeps_vk_name() {
    assert_eq!(pointer_namespace(None), "skwd-wall-vk-pointer");
    assert_eq!(
        pointer_namespace(Some("skwd-paper-backdrop".into())),
        "skwd-paper-backdrop-pointer"
    );
}
