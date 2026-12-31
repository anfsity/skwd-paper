use std::ffi::c_void;

const MATRIX_CELLS: usize = 9;

pub type DisplayMatrix = [i32; MATRIX_CELLS];

unsafe extern "C" {
    fn skwd_av_stream_display_matrix(stream: *const c_void, matrix: *mut i32) -> i32;
}

#[expect(clippy::missing_safety_doc, reason = "stream is null or a live AVStream")]
pub unsafe fn display_matrix(stream: *const c_void) -> Option<DisplayMatrix> {
    let mut matrix = [0; MATRIX_CELLS];
    let found = unsafe { skwd_av_stream_display_matrix(stream, matrix.as_mut_ptr()) };
    (found != 0).then_some(matrix)
}
