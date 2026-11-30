use super::decode_procfs_args;
use super::linux_args_or_procfs;
use pretty_assertions::assert_eq;
use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;

#[test]
fn early_read_matches_arguments_after_runtime_startup() {
    let runtime_args = std::env::args_os().collect::<Vec<_>>();
    assert!(!runtime_args.is_empty());
    assert_eq!(linux_args_or_procfs([]), runtime_args);
}

#[test]
fn procfs_preserves_non_utf8_and_trailing_empty_arguments() {
    let args = [OsString::from_vec(vec![0xff]), OsString::new()];
    assert_eq!(decode_procfs_args(&[0xff, 0, 0]), args.to_vec());
    assert!(decode_procfs_args(&[0xff]).is_empty());
}
