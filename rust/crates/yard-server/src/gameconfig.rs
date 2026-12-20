//! The game's config the system numbers are read from: the game server's
//! own, once its mod has sent it, and the shipyard's install until then.

use std::io;
use std::path::{Path, PathBuf};

use yard_core::catalog::Catalog;
use yard_core::sysrules::Rules;

/// The files the game server sends, by the names it sends them under.
pub const FILES: [&str; 5] = ["BlockConfig.xml", "BlockTypes.properties", "blockBehaviorConfig.xml", "customBlockBehaviorConfig.xml", "server.cfg"];
/// No file of the game's config comes near this.
pub const MAX_FILE: usize = 64 * 1024 * 1024;

pub struct GameConfig {
    install: PathBuf,
    dir: PathBuf,
}

fn rules_in(catalog: &Catalog, block_config: &Path, block_types: &Path, behavior: &[PathBuf], server_cfg: &Path) -> Option<Rules> {
    let xml = std::fs::read_to_string(block_config).ok()?;
    let props = std::fs::read_to_string(block_types).ok()?;
    let behavior: Vec<String> = behavior.iter().filter_map(|p| std::fs::read_to_string(p).ok()).collect();
    let behavior: Vec<&str> = behavior.iter().map(String::as_str).collect();
    let rules = Rules::read(catalog, &xml, &props, &behavior, std::fs::read_to_string(server_cfg).ok().as_deref());
    // A file that is not the game's block config says nothing of any block.
    (!rules.mass.is_empty()).then_some(rules)
}

impl GameConfig {
    pub fn new(install: &Path, data_dir: &Path) -> GameConfig {
        GameConfig { install: install.to_path_buf(), dir: data_dir.join("game-config") }
    }

    #[cfg(test)]
    pub fn install(&self) -> &Path {
        &self.install
    }

    /// The fingerprint of the config the game server sent, if it has sent one.
    pub fn print(&self) -> Option<String> {
        std::fs::read_to_string(self.dir.join("print")).ok().map(|p| p.trim().to_string()).filter(|p| !p.is_empty())
    }

    fn sent(&self, catalog: &Catalog, dir: &Path) -> Option<Rules> {
        rules_in(catalog, &dir.join(FILES[0]), &dir.join(FILES[1]), &[dir.join(FILES[2]), dir.join(FILES[3])], &dir.join(FILES[4]))
    }

    /// The numbers systems are worked out with.
    pub fn rules(&self, catalog: &Catalog) -> Rules {
        if let Some(mut rules) = self.print().and_then(|_| self.sent(catalog, &self.dir)) {
            rules.source = "the game server's own config".to_string();
            return rules;
        }
        let cfg = self.install.join("data/config");
        let custom = self.install.join("customBlockBehaviorConfig/customBlockBehaviorConfig.xml");
        let mut rules = rules_in(catalog, &cfg.join(FILES[0]), &cfg.join(FILES[1]), &[cfg.join(FILES[2]), custom], &self.install.join("server.cfg")).unwrap_or_default();
        rules.source = "the shipyard's own copy of the game: the game server has not sent its config".to_string();
        rules
    }

    /// Takes one file of a config being sent; it counts once [`GameConfig::commit`] is called.
    pub fn put(&self, name: &str, bytes: &[u8]) -> io::Result<()> {
        if !FILES.contains(&name) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a file of the game's config"));
        }
        let incoming = self.dir.join("incoming");
        std::fs::create_dir_all(&incoming)?;
        std::fs::write(incoming.join(name), bytes)
    }

    /// Puts the files sent in the place of the ones before. Refused, with
    /// the old ones left as they were, if they are not a config the numbers can be read from.
    pub fn commit(&self, catalog: &Catalog, print: &str) -> io::Result<()> {
        let incoming = self.dir.join("incoming");
        if self.sent(catalog, &incoming).is_none() {
            let _ = std::fs::remove_dir_all(&incoming);
            return Err(io::Error::new(io::ErrorKind::InvalidData, "the files sent are not the game's block config"));
        }
        for name in FILES {
            let _ = std::fs::remove_file(self.dir.join(name));
            if incoming.join(name).exists() {
                std::fs::rename(incoming.join(name), self.dir.join(name))?;
            }
        }
        let _ = std::fs::remove_dir_all(&incoming);
        std::fs::write(self.dir.join("print"), print)
    }
}
