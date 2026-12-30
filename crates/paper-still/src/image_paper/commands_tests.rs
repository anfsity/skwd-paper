use super::{failure_reason, within_budget};
use paper_control::{STILL_IMAGE_REFUSAL, STILL_SWAP_REFUSAL};
use std::time::{Duration, Instant};

#[test]
fn late_decode_rejected() {
    assert!(within_budget(Instant::now() + Duration::from_mins(1)).is_ok());
    let deadline = Instant::now().checked_sub(Duration::from_secs(1)).unwrap();
    assert!(within_budget(deadline).is_err());
}

#[test]
fn short_failure_reasons() {
    let late = within_budget(Instant::now().checked_sub(Duration::from_secs(1)).unwrap());
    let unreadable = super::decode_image("/w/missing.webp", 0.0, 0);
    let limits = image::ImageError::Limits(image::error::LimitError::from_kind(
        image::error::LimitErrorKind::InsufficientMemory,
    ));
    let cases = [
        (late.unwrap_err(), STILL_IMAGE_REFUSAL, "big.webp took too long to decode"),
        (unreadable.unwrap_err(), STILL_IMAGE_REFUSAL, "big.webp could not be read"),
        (
            anyhow::anyhow!("no configured output"),
            STILL_SWAP_REFUSAL,
            "big.webp could not be shown",
        ),
        (
            anyhow::Error::new(limits).context("decoding image"),
            STILL_IMAGE_REFUSAL,
            "big.webp is too large to decode",
        ),
        (
            anyhow::Error::new(image::ImageError::IoError(std::io::ErrorKind::InvalidData.into())),
            STILL_IMAGE_REFUSAL,
            "big.webp is not a readable image",
        ),
    ];
    for (error, code, reason) in cases {
        assert_eq!(failure_reason("/w/big.webp", &error), (code, reason.to_string()));
    }
}
