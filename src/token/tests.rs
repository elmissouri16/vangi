//! Which process names a token's file. The lines are `ps`'s for apksim 0.109.0, shortened.

use super::*;

const LAUNCHER: &str = "90163 /opt/homebrew/apksim/work/runtime/apksim-client launch /opt/homebrew/apksim /opt/homebrew:/Users/me/Library/Application Support/apksim  -- -Dapksim.headless=true -Dapksim.controlTokenFile=/none/tok -Dapksim.skinsDir=/Users/me/Library/Application Support/apksim/skins /apks/a.apk -- --headless --control-token-file /none/tok /apks/a.apk";

#[test]
fn a_cold_instance_names_the_file_itself_and_a_warm_ones_launcher_does() {
    let cold = "  500 /jre/bin/java -Xmn24m -Dapksim.control=auto -Dapksim.controlTokenFile=/none/own dev.apksim.Main /apks/a.apk";
    let ps = format!("{cold}\n{LAUNCHER}\n");
    assert_eq!(named(&ps, 500, Some("/apks/a.apk")), [PathBuf::from("/none/own")]);
    assert_eq!(named(&ps, 501, Some("/apks/a.apk")), [PathBuf::from("/none/tok")]);
    assert!(named(&ps, 501, Some("/apks/b.apk")).is_empty());
}

#[test]
fn a_launcher_is_not_believed_when_it_may_be_anothers() {
    let ps = format!("{LAUNCHER}\n");
    assert!(named(&ps, 501, None).is_empty(), "two instances claim the APK");
    let two = format!("{LAUNCHER}\n90200 /x/apksim-client launch /x -- -Dapksim.headless=true /apks/a.apk -- /apks/a.apk\n");
    assert!(named(&two, 501, Some("/apks/a.apk")).is_empty(), "two launchers, one with no token");
    let other = LAUNCHER.replace("/work/runtime/apksim-client", "/evil");
    assert!(named(&other, 501, Some("/apks/a.apk")).is_empty());
}
