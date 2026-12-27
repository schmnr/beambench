//! Suggest a local folder only. The owner still selects the folder in the native picker.
use std::path::PathBuf;

fn recognized(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let name = lower.strip_suffix(".exe").unwrap_or(&lower);
    [
        "glaser",
        "ezcad",
        "xcs",
        "xtool creative space",
        "rdworks",
        "laserbox",
        "wecreat makeit",
        "laserpecker design space",
        "lasermk",
        "seacad",
        "lasercad",
        "luban",
        "xtool studio",
        "laserworks",
        "rdcam",
        "laserdrw",
        "lasercut",
        "snapmaker luban",
        "bslapp",
    ]
    .iter()
    .any(|n| {
        name == *n
            || name.strip_prefix(*n).is_some_and(|s| {
                s.starts_with([' ', '-', '_']) || s.starts_with(|c: char| c.is_ascii_digit())
            })
    })
}

#[cfg(windows)]
fn running() -> Vec<PathBuf> {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
                TH32CS_SNAPPROCESS,
            },
            Threading::{
                OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
            },
        },
    };
    let mut dirs = vec![];
    // SAFETY: all output buffers are sized in UTF-16 units. Only handles opened here are closed.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return dirs;
        }
        let mut row: PROCESSENTRY32W = std::mem::zeroed();
        row.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(snap, &mut row);
        while ok != 0 {
            let n = row
                .szExeFile
                .iter()
                .position(|c| *c == 0)
                .unwrap_or(row.szExeFile.len());
            if recognized(&String::from_utf16_lossy(&row.szExeFile[..n])) {
                let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, row.th32ProcessID);
                if !h.is_null() {
                    let mut path = [0u16; 4096];
                    let mut len = path.len() as u32;
                    if QueryFullProcessImageNameW(h, 0, path.as_mut_ptr(), &mut len) != 0
                        && let Ok(s) = String::from_utf16(&path[..len as usize])
                        && !s.starts_with('\\')
                        && let Some(p) = PathBuf::from(s).parent()
                        && super::configuration::eligible(p, true)
                    {
                        dirs.push(p.to_owned());
                    }
                    CloseHandle(h);
                }
            }
            ok = Process32NextW(snap, &mut row);
        }
        CloseHandle(snap);
    }
    dirs
}

#[cfg(windows)]
pub fn suggest() -> Option<PathBuf> {
    let bases = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
        .into_iter()
        .filter_map(|key| {
            let mut base = PathBuf::from(std::env::var_os(key)?);
            if key == "LOCALAPPDATA" {
                base.push("Programs");
            }
            Some(base)
        });
    suggested_directory(running(), bases)
}

#[cfg(any(windows, test))]
fn suggested_directory(
    mut dirs: Vec<PathBuf>,
    bases: impl IntoIterator<Item = PathBuf>,
) -> Option<PathBuf> {
    if dirs.is_empty() {
        for base in bases {
            if base.to_string_lossy().starts_with('\\')
                || !super::configuration::eligible(&base, true)
            {
                continue;
            }
            if let Ok(iter) = std::fs::read_dir(base) {
                dirs.extend(
                    iter.flatten()
                        .take(512)
                        .filter(|f| recognized(&f.file_name().to_string_lossy()))
                        .map(|f| f.path())
                        .filter(|p| super::configuration::eligible(p, true)),
                );
            }
        }
    }
    dirs.sort();
    dirs.dedup();
    if dirs.len() == 1 { dirs.pop() } else { None }
}
#[cfg(not(windows))]
pub fn suggest() -> Option<PathBuf> {
    None
}

// Only inspect names directly inside the selected root and common subfolders.
// Return fixed labels and counts, never private file or directory names.
pub(super) fn inventory(root: &std::path::Path) -> Option<serde_json::Value> {
    let mut areas = vec![];
    let mut recognized_app = false;
    for area in [
        "root", "projects", "jobs", "examples", "samples", "exports", "config", "settings",
        "profiles",
    ] {
        let path = if area == "root" {
            root.to_owned()
        } else {
            root.join(area)
        };
        if !super::configuration::eligible(&path, true) {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(path) else {
            continue;
        };
        let mut projects = 0;
        let mut settings = 0;
        let mut limited = false;
        for (i, item) in entries.flatten().take(1025).enumerate() {
            if i == 1024 {
                limited = true;
                break;
            }
            let p = item.path();
            let ext = p
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase();
            if !item.file_type().is_ok_and(|t| t.is_file()) {
                continue;
            }
            match ext.as_str() {
                "exe" if area == "root" && recognized(&item.file_name().to_string_lossy()) => {
                    recognized_app = true
                }
                "lbrn" | "lbrn2" | "gcode" | "nc" | "rd" | "ezd" | "xcs" | "plt" | "hpgl"
                | "lzr" | "las" | "svg" => projects += 1,
                "ini" | "cfg" | "conf" | "yaml" | "yml" | "toml"
                    if matches!(area, "settings" | "config" | "profiles") =>
                {
                    settings += 1
                }
                _ => {}
            }
        }
        if projects + settings > 0 {
            areas.push(serde_json::json!({"area":area,"projects":projects,"settings":settings,"limited":limited}));
        }
    }
    if !recognized_app && areas.is_empty() {
        return None;
    }
    Some(serde_json::json!({"recognizedApp":recognized_app,"areas":areas}))
}

#[cfg(test)]
mod tests {
    #[test]
    fn inventory_hides_names_and_skips_unrelated_directories() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        for dir in ["projects", "private"] {
            std::fs::create_dir(p.join(dir)).unwrap();
            std::fs::write(p.join(dir).join("SECRET.lbrn2"), "secret").unwrap();
        }
        std::fs::write(p.join("RDWorks.exe"), "").unwrap();
        let result = super::inventory(p).unwrap();
        assert_eq!(result["recognizedApp"], true);
        assert_eq!(result["areas"].as_array().unwrap().len(), 1);
        assert_eq!(result["areas"][0]["projects"], 1);
        assert!(!result.to_string().contains("SECRET"));
    }
    #[test]
    fn app_names() {
        assert!(super::recognized("GLaser.exe"));
        assert!(super::recognized("EZCad2.exe"));
        assert!(!super::recognized("unrelated.exe"));
        assert!(!super::recognized("GLaserCopy.exe"));
    }

    #[test]
    fn suggest_only_one_installation_and_prefer_a_running_one() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let first = root.join("GLaser");
        let second = root.join("EZCad2");
        let suggest =
            |running| super::suggested_directory(running, [root.to_owned(), root.to_owned()]);
        std::fs::write(root.join("GLaser.exe"), "").unwrap();
        std::fs::create_dir(root.join("GLaserCopy")).unwrap();
        assert_eq!(suggest(vec![]), None);
        std::fs::create_dir(&first).unwrap();
        assert_eq!(suggest(vec![]), Some(first.clone()));
        std::fs::create_dir(&second).unwrap();
        assert_eq!(suggest(vec![]), None);
        assert_eq!(
            suggest(vec![first.clone(), first.clone()]),
            Some(first.clone())
        );
        assert_eq!(suggest(vec![first, second]), None);
    }

    #[test]
    #[ignore = "requires a local manufacturer installation on Windows"]
    fn local_suggestion() {
        let folder = super::suggest().unwrap();
        assert_eq!(
            folder.canonicalize().unwrap(),
            std::path::PathBuf::from(std::env::var_os("BB_SELECTED").unwrap())
                .canonicalize()
                .unwrap()
        );
    }
}
