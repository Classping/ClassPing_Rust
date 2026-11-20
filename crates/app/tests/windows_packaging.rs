//! Static regression checks for the two Windows installer definitions.
//!
//! The NSIS installer is built on macOS and the Inno installer in CI, so these
//! tests keep their user-visible identity and locked-executable policy aligned
//! even when a Windows machine is not available to run either installer.

const NSIS: &str = include_str!("../../../packaging/windows/ClassPing.nsi");
const INNO: &str = include_str!("../../../packaging/windows/ClassPing.iss");
const WINDOWS_RESOURCES: &str = include_str!("../build.rs");

#[test]
fn windows_packages_name_classping_as_the_publisher() {
    assert!(NSIS.contains("VIAddVersionKey \"CompanyName\" \"ClassPing\""));
    assert!(NSIS.contains("\"Publisher\" \"ClassPing\""));
    assert!(INNO.contains("AppPublisher=ClassPing"));
    assert!(WINDOWS_RESOURCES.contains(".set(\"CompanyName\", \"ClassPing\")"));
}

#[test]
fn nsis_refuses_to_overwrite_a_running_main_executable() {
    assert!(NSIS.contains("tasklist.exe"));
    assert!(NSIS.contains("MB_RETRYCANCEL"));
    assert!(NSIS.contains("ClassPing.installing.exe"));
    assert!(!NSIS.contains("File \"/oname=ClassPing.exe\""));
}

#[test]
fn inno_closes_the_app_before_replacing_it() {
    assert!(INNO.contains("CloseApplications=yes"));
    assert!(INNO.contains("RestartApplications=no"));
}
