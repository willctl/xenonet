//! Xenolith.app (macOS): the tray in an app bundle, so that macOS knows it by a name and an icon, in its
//! notifications, Login Items and Activity Monitor. The installer makes it from the plain program that
//! the archive has, and signs it for this Mac (ad hoc), since macOS shows no notification of an app
//! whose signature doesn't fit it.

use super::InstallError;
use super::sys::run;
use std::path::Path;

/// The app in the tray's folder, and the program in the app.
pub const APP: &str = "Xenolith.app";
pub const EXE: &str = "Xenolith.app/Contents/MacOS/xenolith-tray";
const ID: &str = "dev.xenolith.app";

/// The window shows the service at http://127.0.0.1, which macOS refuses to an app that doesn't say it
/// will use plain HTTP there.
fn info_plist() -> String {
    let v = xenolith_core::VERSION;
    let text = |k: &str, v: &str| format!("  <key>{k}</key><string>{v}</string>\n");
    let yes = |k: &str| format!("  <key>{k}</key><true/>\n");
    [
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n"
            .to_string(),
        text("CFBundleIdentifier", ID),
        text("CFBundleName", "Xenolith"),
        text("CFBundleDisplayName", "Xenolith"),
        text("CFBundleExecutable", "xenolith-tray"),
        text("CFBundleIconFile", "Xenolith"),
        text("CFBundlePackageType", "APPL"),
        text("CFBundleInfoDictionaryVersion", "6.0"),
        text("CFBundleShortVersionString", v),
        text("CFBundleVersion", v),
        yes("LSUIElement"),
        yes("NSHighResolutionCapable"),
        format!("  <key>NSAppTransportSecurity</key>\n  <dict>\n  {}  {}  </dict>\n", yes("NSAllowsLocalNetworking"), yes("NSAllowsArbitraryLoadsInWebContent")),
        "</dict>\n</plist>\n".into(),
    ]
    .concat()
}

/// Everything of the app but the program, which is in place, then its signature. `sandbox`: macOS isn't
/// told of an app that a test made.
pub fn finish(tray_dir: &Path, icons: &Path, sandbox: bool) -> Result<Vec<String>, InstallError> {
    let app = tray_dir.join(APP);
    let err = |e: std::io::Error| InstallError(format!("cannot make {}: {e}", app.display()));
    std::fs::create_dir_all(app.join("Contents/Resources")).map_err(err)?;
    std::fs::write(app.join("Contents/Info.plist"), info_plist()).map_err(err)?;
    let icns = icons.join("xenolith.icns");
    if icns.exists() {
        std::fs::copy(&icns, app.join("Contents/Resources/Xenolith.icns")).map_err(err)?;
    }
    let path = app.to_string_lossy();
    let signed = run(Path::new("/usr/bin/codesign"), &["--force", "--sign", "-", "--identifier", ID, &path]);
    let mut done = vec![if signed.ok { format!("{APP}: signed for this Mac") } else { format!("{APP}: not signed ({}), so notifications may come from Script Editor", signed.last_line()) }];
    if !sandbox {
        // So that its icon and name are known before the first notification.
        let register = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister";
        if !run(Path::new(register), &["-f", &path]).ok {
            done.push(format!("{APP}: macOS will notice it by itself later"));
        }
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_app_has_a_name_an_icon_and_leave_to_show_the_window() {
        let dir = std::env::temp_dir().join(format!("xenolith-app-{}", xenolith_core::text::random_hex(8)));
        let icons = dir.join("icons");
        std::fs::create_dir_all(&icons).unwrap();
        std::fs::write(icons.join("xenolith.icns"), "icns").unwrap();
        finish(&dir, &icons, true).unwrap();
        let plist = std::fs::read_to_string(dir.join(APP).join("Contents/Info.plist")).unwrap();
        for must in [
            "<key>CFBundleName</key><string>Xenolith</string>",
            "<key>CFBundleExecutable</key><string>xenolith-tray</string>",
            "<key>LSUIElement</key><true/>",
            "<key>NSAllowsLocalNetworking</key><true/>",
        ] {
            assert!(plist.contains(must), "{must}: {plist}");
        }
        assert_eq!(plist.matches("<dict>").count(), plist.matches("</dict>").count());
        assert!(EXE.starts_with(APP) && EXE.ends_with("/xenolith-tray"));
        assert!(dir.join(APP).join("Contents/Resources/Xenolith.icns").exists());
        let _ = std::fs::remove_dir_all(dir);
    }
}
