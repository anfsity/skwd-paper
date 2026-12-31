use super::queue_sync_from_status;

#[test]
fn status_queue_sync() {
    assert_eq!(queue_sync_from_status(1), Some(false));
    assert_eq!(queue_sync_from_status(2), Some(true));
}

#[test]
fn status_unknown_values() {
    assert_eq!(queue_sync_from_status(0), None);
    assert_eq!(queue_sync_from_status(-1), None);
    assert_eq!(queue_sync_from_status(3), None);
}

unsafe extern "C" {
    fn skwd_h264_frame_num(frame_num: u32, current: u32, frame_bits: u32) -> u32;
}

fn shifted(frame_num: u32, current: u32, frame_bits: u32) -> u32 {
    unsafe { skwd_h264_frame_num(frame_num, current, frame_bits) }
}

#[test]
fn shift_orders_wrapped_references() {
    let references = [0, 15, 14];
    let moved = references.map(|frame_num| shifted(frame_num, 1, 4));
    assert_eq!(moved, [14, 13, 12]);
    assert_eq!(shifted(1, 1, 4), 15);
}

#[test]
fn shift_keeps_unwrapped_order() {
    assert_eq!([5, 4, 2].map(|frame_num| shifted(frame_num, 6, 4)), [14, 13, 11]);
    assert_eq!(shifted(0, 0, 4), 15);
    assert_eq!(shifted(300, 301, 9), 510);
}
