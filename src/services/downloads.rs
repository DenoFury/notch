//! Downloads in progress: browsers write a partial file and rename it when it's done.
use std::path::{Path, PathBuf};
use std::time::Instant;

const PARTIAL: [&str; 5] = [".crdownload", ".part", ".partial", ".download", ".opdownload"];

pub struct Item {
    file: String,
    pub name: String,
    pub size: u64,
    pub speed: f64,
    at: Instant,
}

#[derive(Default)]
pub struct Downloads {
    pub folder: PathBuf,
    pub active: Vec<Item>,
}

fn final_name(file: &str) -> &str {
    let l = file.to_lowercase();
    PARTIAL.iter().find(|e| l.ends_with(*e)).and_then(|e| file.get(..file.len() - e.len())).unwrap_or(file)
}

/// Chrome's name for a download before it knows the real one.
fn unnamed(file: &str) -> bool {
    file.to_lowercase().starts_with("unconfirmed ")
}

/// The partial files in a folder.
pub fn partial(folder: &Path) -> Vec<String> {
    let Ok(d) = std::fs::read_dir(folder) else { return Vec::new() };
    d.flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| {
            let l = n.to_lowercase();
            PARTIAL.iter().any(|e| l.ends_with(e))
        })
        .collect()
}

pub fn human(b: f64) -> String {
    match b {
        b if b < 1024.0 => format!("{b:.0} B"),
        b if b < 1048576.0 => format!("{:.0} KB", b / 1024.0),
        b if b < 1073741824.0 => format!("{:.1} MB", b / 1048576.0),
        b => format!("{:.1} GB", b / 1073741824.0),
    }
}

impl Downloads {
    fn size(&self, f: &str) -> u64 {
        std::fs::metadata(self.folder.join(f)).map(|m| m.len()).unwrap_or(0)
    }

    /// Take a new list of partial files. Returns the names that started and the files that finished.
    pub fn update(&mut self, files: Vec<String>) -> (Vec<String>, Vec<PathBuf>) {
        let gone: Vec<Item> = {
            let (keep, gone) = std::mem::take(&mut self.active).into_iter().partition(|i| files.contains(&i.file));
            self.active = keep;
            gone
        };
        // "Unconfirmed 123.crdownload" becoming "name.crdownload" is the same download getting its name
        let mut renamed = gone.iter().filter(|i| unnamed(&i.file)).count();
        let mut started = Vec::new();
        for f in files {
            if self.active.iter().any(|i| i.file == f) {
                continue;
            }
            let name = if unnamed(&f) { "a file".to_string() } else { final_name(&f).to_string() };
            if renamed > 0 {
                renamed -= 1;
            } else {
                started.push(name.clone());
            }
            self.active.push(Item { size: self.size(&f), name, speed: 0.0, at: Instant::now(), file: f });
        }
        let done = gone.iter().filter(|i| !unnamed(&i.file)).map(|i| self.folder.join(final_name(&i.file))).filter(|p| p.is_file()).collect();
        (started, done)
    }

    /// Re-read the sizes, about once a second while something is downloading.
    pub fn measure(&mut self) {
        for i in 0..self.active.len() {
            let size = self.size(&self.active[i].file);
            let it = &mut self.active[i];
            let dt = it.at.elapsed().as_secs_f64();
            if dt < 0.3 {
                continue;
            }
            let now = size.saturating_sub(it.size) as f64 / dt;
            it.speed = if it.speed == 0.0 { now } else { it.speed * 0.5 + now * 0.5 };
            it.size = size;
            it.at = Instant::now();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn life_of_a_download() {
        let dir = std::env::temp_dir().join(format!("notch-dl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut d = Downloads { folder: dir.clone(), active: Vec::new() };
        let put = |n: &str| std::fs::write(dir.join(n), b"12345").unwrap();

        put("Unconfirmed 77.crdownload");
        assert_eq!(d.update(partial(&dir)), (vec!["a file".to_string()], vec![]));
        std::fs::rename(dir.join("Unconfirmed 77.crdownload"), dir.join("Photos.ZIP.crdownload")).unwrap();
        assert_eq!(d.update(partial(&dir)), (vec![], vec![]), "getting its real name is not a new download");
        assert_eq!((d.active[0].name.as_str(), d.active[0].size), ("Photos.ZIP", 5));
        std::fs::rename(dir.join("Photos.ZIP.crdownload"), dir.join("Photos.ZIP")).unwrap();
        assert_eq!(d.update(partial(&dir)), (vec![], vec![dir.join("Photos.ZIP")]));

        put("b.iso.part");
        assert_eq!(d.update(partial(&dir)).0, vec!["b.iso".to_string()]);
        std::fs::remove_file(dir.join("b.iso.part")).unwrap();
        assert_eq!(d.update(partial(&dir)), (vec![], vec![]), "a cancelled download doesn't count as finished");
        assert!(d.active.is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(human(41.0 * 1048576.0), "41.0 MB");
    }
}
