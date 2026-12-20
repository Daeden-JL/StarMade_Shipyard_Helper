//! Who may use the shipyard, and what each of them may see and change.
//!
//! Accounts belong to players of the game server. A player gets in by asking
//! the game for a link (a chat command there; the game's agent fetches the
//! link here and tells it to the player), which only a player who is online
//! can do. Or by an email link, or by a password set after either; an account
//! made by email can do nothing until a player in the game is linked to it
//! with a code typed into the game's chat.
//!
//! Designs belong to players, by name. Who is in which faction is what the
//! game's agent last reported: the shipyard keeps no faction lists of its own.
//! Administrators are named in the server's configuration, and choose what
//! players may see and do.
//!
//! All of it is off unless the configuration turns it on; then every request
//! under `/api` passes [`Auth::gate`].

pub use yard_core::api::{AccessSettings as Settings, Me, UserInfo};
use rand::Rng;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// How long a link or a code from here can be used, once.
pub const LINK_MINUTES: u64 = 15;
/// How long a browser stays signed in.
const SESSION_DAYS: u64 = 30;
/// A report of who is online older than this says nothing any more.
const PRESENCE_SECS: u64 = 90;
pub const COOKIE: &str = "yard_session";
pub const MIN_PASSWORD: usize = 8;
/// Wrong passwords in a row before sign-in by password rests for a minute.
const TRIES: u32 = 5;
/// How many sign-in pages can be waiting for their code to be typed.
const MAX_WAITING: usize = 2000;

/// How mail leaves.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MailConfig {
    pub host: String,
    pub port: u16,
    pub user: Option<String>,
    pub password: Option<String>,
    pub from: String,
}

#[derive(Clone, Debug, Default)]
pub struct AuthConfig {
    pub enabled: bool,
    /// Players who administer the shipyard, by their names in the game.
    pub admins: Vec<String>,
    /// The address players reach the shipyard at, for links: "https://yard.example.com".
    pub public_url: Option<String>,
    pub mail: Option<MailConfig>,
}

impl AuthConfig {
    pub fn from_env() -> Self {
        let var = |name: &str| std::env::var(name).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
        let mail = var("YARD_SMTP_HOST").zip(var("YARD_MAIL_FROM")).map(|(host, from)| MailConfig {
            host,
            port: var("YARD_SMTP_PORT").and_then(|p| p.parse().ok()).unwrap_or(587),
            user: var("YARD_SMTP_USER"),
            password: var("YARD_SMTP_PASSWORD"),
            from,
        });
        Self {
            enabled: var("YARD_AUTH").is_some_and(|v| matches!(v.to_lowercase().as_str(), "on" | "1" | "true" | "yes")),
            admins: var("YARD_ADMINS").map(|v| v.split(',').map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).collect()).unwrap_or_default(),
            public_url: var("YARD_PUBLIC_URL").map(|u| u.trim_end_matches('/').to_string()),
            mail,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct User {
    id: String,
    #[serde(default)]
    email: Option<String>,
    /// An Argon2 hash, never the password.
    #[serde(default)]
    password: Option<String>,
    /// The player in the game this account is.
    #[serde(default)]
    player: Option<String>,
    created: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Session {
    /// SHA-256 of the cookie's value: the file holds nothing that signs anyone in.
    hash: String,
    user: String,
    expires: u64,
}

/// A faction as the game reported it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Faction {
    pub id: i32,
    pub name: String,
    /// Player names.
    #[serde(default)]
    pub members: Vec<String>,
}

/// What the game's agent says about players, every few seconds.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Presence {
    /// Names of the players in the game now.
    pub online: Vec<String>,
    /// Every faction with players in it.
    #[serde(default)]
    pub factions: Vec<Faction>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    users: Vec<User>,
    sessions: Vec<Session>,
    /// Design id to the name of the player it belongs to.
    owners: BTreeMap<String, String>,
    settings: Settings,
    /// The factions as last reported, for when the game is away.
    factions: Vec<Faction>,
    /// The mail server administrators set on the page; it goes before the
    /// one in the server's configuration.
    mail: Option<MailConfig>,
}

enum Purpose {
    /// Asked for in the game by this player.
    Player(String),
    /// Sent to this address.
    Email(String),
    /// Sent to this address to add it to this account.
    AddEmail(String, String),
}

#[derive(Default)]
struct Live {
    /// One-time links by the hash of their token.
    links: BTreeMap<String, (Purpose, Instant)>,
    /// Codes to type in the game, each for an account.
    codes: BTreeMap<String, (String, Instant)>,
    /// Codes shown on the sign-in page of a browser nobody is signed in on,
    /// for a player to type in the game: the hash of that browser's secret,
    /// when the code was made, and the account of the player who typed it.
    waiting: BTreeMap<String, (String, Instant, Option<String>)>,
    online: Vec<String>,
    heard: Option<Instant>,
    /// Wrong passwords per name, and when the count started.
    tries: BTreeMap<String, (u32, Instant)>,
    /// When each address was last written to.
    mailed: BTreeMap<String, Instant>,
    /// Mail that would have left, when there is no mail server (tests).
    pub outbox: Vec<(String, String)>,
}

/// Who a request is from.
#[derive(Clone, Debug, PartialEq)]
pub struct Viewer {
    pub user: String,
    pub player: String,
    pub admin: bool,
}

/// What a viewer may do with a design.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Access {
    None,
    See,
    Edit,
    /// Its owner, or an administrator.
    Own,
}

pub struct Auth {
    pub config: AuthConfig,
    file: PathBuf,
    saved: Mutex<Saved>,
    live: Mutex<Live>,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn same_name(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

fn digest(text: &str) -> String {
    Sha256::digest(text.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

fn secret(bytes: usize) -> String {
    let mut rng = rand::rngs::OsRng;
    (0..bytes).map(|_| format!("{:02x}", rng.gen::<u8>())).collect()
}

/// A code short enough to type into the game's chat, without letters and
/// digits that look alike.
fn code() -> String {
    const LETTERS: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";
    let mut rng = rand::rngs::OsRng;
    (0..6).map(|_| LETTERS[rng.gen_range(0..LETTERS.len())] as char).collect()
}

fn hash_password(password: &str) -> Result<String, String> {
    use argon2::password_hash::{PasswordHasher, SaltString};
    let salt = SaltString::generate(&mut rand::rngs::OsRng);
    argon2::Argon2::default().hash_password(password.as_bytes(), &salt).map(|h| h.to_string()).map_err(|e| e.to_string())
}

fn password_matches(hash: &str, password: &str) -> bool {
    use argon2::password_hash::{PasswordHash, PasswordVerifier};
    PasswordHash::new(hash).is_ok_and(|parsed| argon2::Argon2::default().verify_password(password.as_bytes(), &parsed).is_ok())
}

pub fn valid_email(email: &str) -> bool {
    let Some((name, host)) = email.split_once('@') else { return false };
    !name.is_empty() && host.contains('.') && !host.starts_with('.') && !host.ends_with('.') && email.len() <= 254 && !email.chars().any(|c| c.is_whitespace() || c.is_control() || matches!(c, '<' | '>' | ',' | ';'))
}

impl Auth {
    pub fn open(data_dir: &Path, config: AuthConfig) -> Self {
        let file = data_dir.join("accounts.json");
        let mut saved: Saved = std::fs::read(&file).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
        let at = now();
        saved.sessions.retain(|s| s.expires > at);
        if config.enabled {
            tracing::info!("accounts are on: {} account(s), administrators: {}", saved.users.len(), if config.admins.is_empty() { "none named (set YARD_ADMINS)".to_string() } else { config.admins.join(", ") });
            if config.public_url.is_none() {
                tracing::warn!("YARD_PUBLIC_URL is not set: no sign-in links can be made");
            }
        }
        Self { config, file, saved: Mutex::new(saved), live: Mutex::default() }
    }

    pub fn enabled(&self) -> bool {
        self.config.enabled
    }

    fn store(&self, saved: &Saved) {
        let written = serde_json::to_vec_pretty(saved).map_err(|e| e.to_string()).and_then(|bytes| {
            let part = self.file.with_extension("json.part");
            std::fs::write(&part, bytes).and_then(|()| std::fs::rename(&part, &self.file)).map_err(|e| e.to_string())
        });
        if let Err(why) = written {
            tracing::error!("accounts could not be saved to {}: {why}", self.file.display());
        }
    }

    /// The mail server in use: the one set on the page, else the configuration's.
    pub fn mail(&self) -> Option<MailConfig> {
        self.saved.lock().unwrap().mail.clone().or_else(|| self.config.mail.clone())
    }

    /// How mail is set up, as administrators see it: never the password.
    pub fn mail_view(&self) -> yard_core::api::MailView {
        let own = self.saved.lock().unwrap().mail.clone();
        let from_config = own.is_none() && self.config.mail.is_some();
        match own.or_else(|| self.config.mail.clone()) {
            Some(m) => yard_core::api::MailView { on: true, from_config, host: m.host, port: m.port, user: m.user.unwrap_or_default(), from: m.from, has_password: m.password.is_some() },
            None => yard_core::api::MailView { port: 587, ..Default::default() },
        }
    }

    /// Sets the mail server. An empty password keeps the one there is.
    pub fn set_mail(&self, change: yard_core::api::MailChange) -> Result<(), String> {
        let host = change.host.trim().to_string();
        let from = change.from.trim().to_string();
        if host.is_empty() || host.contains(char::is_whitespace) {
            return Err("Give the mail server's host name, such as smtp.example.com.".into());
        }
        if from.parse::<lettre::message::Mailbox>().is_err() {
            return Err("The from-address must be an email address, such as shipyard@example.com.".into());
        }
        let mut saved = self.saved.lock().unwrap();
        let kept = saved.mail.as_ref().or(self.config.mail.as_ref()).and_then(|m| m.password.clone());
        let password = Some(change.password).filter(|p| !p.is_empty()).or(kept);
        let user = Some(change.user.trim().to_string()).filter(|u| !u.is_empty());
        saved.mail = Some(MailConfig { host, port: if change.port == 0 { 587 } else { change.port }, password: password.filter(|_| user.is_some()), user, from });
        self.store(&saved);
        Ok(())
    }

    /// Forgets the mail server set on the page.
    pub fn clear_mail(&self) {
        let mut saved = self.saved.lock().unwrap();
        saved.mail = None;
        self.store(&saved);
    }

    /// Sends a line to an address, to see that mail leaves. Blocking.
    pub fn test_mail(&self, to: &str) -> Result<(), String> {
        if !valid_email(to.trim()) {
            return Err("That is not an email address.".into());
        }
        self.mail().ok_or("No mail server is set.")?;
        self.send(to.trim(), "A test from the shipyard", "Mail from the shipyard reaches you. Nothing else to do.
".into())
    }

    pub fn is_admin(&self, player: &str) -> bool {
        self.config.admins.iter().any(|a| same_name(a, player))
    }

    pub fn settings(&self) -> Settings {
        self.saved.lock().unwrap().settings.clone()
    }

    pub fn set_settings(&self, settings: Settings) {
        let mut saved = self.saved.lock().unwrap();
        saved.settings = settings;
        self.store(&saved);
    }

    // ---- what the game says ----

    /// The game's agent says who is online and who is in which faction.
    pub fn heard(&self, presence: Presence) {
        {
            let mut live = self.live.lock().unwrap();
            live.online = presence.online;
            live.heard = Some(Instant::now());
        }
        let mut saved = self.saved.lock().unwrap();
        if saved.factions != presence.factions {
            saved.factions = presence.factions;
            self.store(&saved);
        }
    }

    pub fn game_heard(&self) -> bool {
        self.live.lock().unwrap().heard.is_some_and(|at| at.elapsed() < Duration::from_secs(PRESENCE_SECS))
    }

    pub fn online(&self, player: &str) -> bool {
        let live = self.live.lock().unwrap();
        live.heard.is_some_and(|at| at.elapsed() < Duration::from_secs(PRESENCE_SECS)) && live.online.iter().any(|p| same_name(p, player))
    }

    fn faction_in<'a>(factions: &'a [Faction], player: &str) -> Option<&'a Faction> {
        factions.iter().find(|f| f.members.iter().any(|m| same_name(m, player)))
    }

    pub fn faction_of(&self, player: &str) -> Option<Faction> {
        Self::faction_in(&self.saved.lock().unwrap().factions, player).cloned()
    }

    // ---- designs ----

    pub fn owner(&self, design: &str) -> Option<String> {
        self.saved.lock().unwrap().owners.get(design).cloned()
    }

    /// The design is this player's from now on.
    pub fn own(&self, design: &str, player: &str) {
        let mut saved = self.saved.lock().unwrap();
        if saved.owners.get(design).map(String::as_str) != Some(player) {
            saved.owners.insert(design.to_string(), player.to_string());
            self.store(&saved);
        }
    }

    /// The design is this player's, if it is nobody's yet.
    pub fn own_if_free(&self, design: &str, player: &str) {
        if !player.is_empty() && self.owner(design).is_none() {
            self.own(design, player);
        }
    }

    pub fn disown(&self, design: &str) {
        let mut saved = self.saved.lock().unwrap();
        if saved.owners.remove(design).is_some() {
            self.store(&saved);
        }
    }

    /// What this viewer may do with this design. With accounts off (no
    /// viewer), everything.
    pub fn access(&self, viewer: Option<&Viewer>, design: &str) -> Access {
        let Some(viewer) = viewer else { return Access::Own };
        if viewer.admin {
            return Access::Own;
        }
        let saved = self.saved.lock().unwrap();
        let s = &saved.settings;
        let Some(owner) = saved.owners.get(design) else {
            return if s.unowned_edit { Access::Edit } else if s.unowned_see { Access::See } else { Access::None };
        };
        if same_name(owner, &viewer.player) {
            return Access::Own;
        }
        let mates = Self::faction_in(&saved.factions, &viewer.player).is_some_and(|f| f.members.iter().any(|m| same_name(m, owner)));
        if mates && s.faction_see {
            return if s.faction_edit { Access::Edit } else { Access::See };
        }
        if s.see_all { Access::See } else { Access::None }
    }

    // ---- accounts ----

    fn me_of(&self, saved: &Saved, user: Option<&User>) -> Me {
        let player = user.and_then(|u| u.player.clone());
        Me {
            auth: self.config.enabled,
            signed_in: user.is_some(),
            email: user.and_then(|u| u.email.clone()),
            has_password: user.is_some_and(|u| u.password.is_some()),
            admin: player.as_deref().is_some_and(|p| self.is_admin(p)),
            faction: player.as_deref().and_then(|p| Self::faction_in(&saved.factions, p)).map(|f| f.name.clone()),
            online: player.as_deref().is_some_and(|p| self.online(p)),
            player,
            game: self.game_heard(),
            mail: saved.mail.is_some() || self.config.mail.is_some(),
            settings: saved.settings.clone(),
        }
    }

    /// The account a session cookie belongs to.
    fn user_of(saved: &Saved, token: &str) -> Option<User> {
        if token.is_empty() {
            return None;
        }
        let hash = digest(token);
        let at = now();
        let session = saved.sessions.iter().find(|s| s.hash == hash && s.expires > at)?;
        saved.users.iter().find(|u| u.id == session.user).cloned()
    }

    pub fn me(&self, token: &str) -> Me {
        let saved = self.saved.lock().unwrap();
        let user = Self::user_of(&saved, token);
        self.me_of(&saved, user.as_ref())
    }

    /// Who a session cookie is, once a player is linked. Err(true) for a
    /// signed-in account with no player yet, Err(false) for nobody.
    pub fn viewer(&self, token: &str) -> Result<Viewer, bool> {
        let saved = self.saved.lock().unwrap();
        let user = Self::user_of(&saved, token).ok_or(false)?;
        let player = user.player.ok_or(true)?;
        Ok(Viewer { admin: self.is_admin(&player), user: user.id, player })
    }

    /// Signs this account in: the value for the cookie.
    fn session(&self, saved: &mut Saved, user: &str) -> String {
        let token = secret(32);
        let at = now();
        saved.sessions.retain(|s| s.expires > at);
        saved.sessions.push(Session { hash: digest(&token), user: user.to_string(), expires: at + SESSION_DAYS * 86_400 });
        self.store(saved);
        token
    }

    pub fn sign_out(&self, token: &str) {
        let hash = digest(token);
        let mut saved = self.saved.lock().unwrap();
        saved.sessions.retain(|s| s.hash != hash);
        self.store(&saved);
    }

    /// The cookie header that signs a browser in (or, with an empty value, out).
    pub fn cookie(&self, token: &str) -> String {
        let secure = if self.config.public_url.as_deref().is_some_and(|u| u.starts_with("https://")) { "; Secure" } else { "" };
        let age = if token.is_empty() { 0 } else { SESSION_DAYS * 86_400 };
        format!("{COOKIE}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={age}{secure}")
    }

    /// Signing in by password needs the player in the game, where that is asked.
    fn may_enter(&self, saved: &Saved, user: &User) -> Result<(), String> {
        let Some(player) = &user.player else { return Ok(()) };
        if !saved.settings.require_online || self.is_admin(player) || self.online(player) {
            return Ok(());
        }
        Err(format!("{player} is not in the game right now. Join the game server, then sign in; or ask for a link there with /shipyard."))
    }

    /// Sign-in with a password, by email address or player name.
    pub fn sign_in(&self, name: &str, password: &str) -> Result<String, String> {
        let name = name.trim();
        let key = name.to_lowercase();
        {
            let mut live = self.live.lock().unwrap();
            live.tries.retain(|_, (_, since)| since.elapsed() < Duration::from_secs(60));
            if live.tries.get(&key).is_some_and(|(n, _)| *n >= TRIES) {
                return Err("Too many wrong passwords. Wait a minute, then try again.".into());
            }
        }
        let mut saved = self.saved.lock().unwrap();
        let found = saved.users.iter().find(|u| u.email.as_deref().is_some_and(|e| same_name(e, name)) || u.player.as_deref().is_some_and(|p| same_name(p, name))).cloned();
        let right = found.as_ref().filter(|u| u.password.as_deref().is_some_and(|hash| password_matches(hash, password)));
        let Some(user) = right else {
            let mut live = self.live.lock().unwrap();
            let entry = live.tries.entry(key).or_insert((0, Instant::now()));
            entry.0 += 1;
            return Err("That name and password do not match an account. An account gets its password after signing in with a link.".into());
        };
        self.may_enter(&saved, user)?;
        let id = user.id.clone();
        Ok(self.session(&mut saved, &id))
    }

    pub fn set_password(&self, token: &str, password: &str) -> Result<(), String> {
        if password.chars().count() < MIN_PASSWORD {
            return Err(format!("A password needs at least {MIN_PASSWORD} characters."));
        }
        let hash = hash_password(password)?;
        let mut saved = self.saved.lock().unwrap();
        let id = Self::user_of(&saved, token).ok_or("Sign in first.")?.id;
        if let Some(user) = saved.users.iter_mut().find(|u| u.id == id) {
            user.password = Some(hash);
        }
        self.store(&saved);
        Ok(())
    }

    fn link_url(&self, purpose: Purpose) -> Result<String, String> {
        let base = self.config.public_url.as_deref().ok_or("This shipyard does not know its own address (YARD_PUBLIC_URL), so it cannot make links.")?;
        let token = secret(24);
        let mut live = self.live.lock().unwrap();
        live.links.retain(|_, (_, made)| made.elapsed() < Duration::from_secs(LINK_MINUTES * 60));
        live.links.insert(digest(&token), (purpose, Instant::now()));
        Ok(format!("{base}/auth/link/{token}"))
    }

    /// A link that signs this player in, for the game's agent to tell them.
    /// Only the agent may ask, and it asks for players who are in the game.
    pub fn player_link(&self, player: &str) -> Result<String, String> {
        if player.trim().is_empty() {
            return Err("No player was named.".into());
        }
        self.link_url(Purpose::Player(player.trim().to_string()))
    }

    fn send(&self, to: &str, subject: &str, text: String) -> Result<(), String> {
        let Some(mail) = &self.mail() else {
            // Kept for tests to read; with accounts on and no mail server the
            // routes refuse before coming here.
            self.live.lock().unwrap().outbox.push((to.to_string(), text));
            return Ok(());
        };
        use lettre::Transport;
        let message = lettre::Message::builder()
            .from(mail.from.parse().map_err(|e| format!("YARD_MAIL_FROM is not an address: {e}"))?)
            .to(to.parse().map_err(|_| "That is not an email address.".to_string())?)
            .subject(subject)
            .body(text)
            .map_err(|e| e.to_string())?;
        let mut builder = if mail.port == 465 { lettre::SmtpTransport::relay(&mail.host) } else { lettre::SmtpTransport::starttls_relay(&mail.host) }.map_err(|e| e.to_string())?.port(mail.port).timeout(Some(Duration::from_secs(20)));
        if let (Some(user), Some(password)) = (&mail.user, &mail.password) {
            builder = builder.credentials(lettre::transport::smtp::authentication::Credentials::new(user.clone(), password.clone()));
        }
        builder.build().send(&message).map(|_| ()).map_err(|e| {
            tracing::error!("mail to {to} did not leave: {e}");
            format!("The email could not be sent ({e}). Signing in from the game still works.")
        })
    }

    fn may_mail(&self, email: &str) -> Result<(), String> {
        let mut live = self.live.lock().unwrap();
        live.mailed.retain(|_, at| at.elapsed() < Duration::from_secs(60));
        if live.mailed.contains_key(email) {
            return Err("A link was sent to that address a moment ago. Look for it, or wait a minute.".into());
        }
        live.mailed.insert(email.to_string(), Instant::now());
        Ok(())
    }

    /// Sends a sign-in link to an address; an address not seen before gets an
    /// account by using it. Blocking.
    pub fn email_link(&self, email: &str) -> Result<(), String> {
        let email = email.trim().to_lowercase();
        if !valid_email(&email) {
            return Err("That is not an email address.".into());
        }
        self.may_mail(&email)?;
        let url = self.link_url(Purpose::Email(email.clone()))?;
        self.send(&email, "Your shipyard sign-in link", format!("Open this link to sign in to the shipyard:\n\n{url}\n\nIt works once, for {LINK_MINUTES} minutes. If you did not ask for it, do nothing.\n"))
    }

    /// Sends a link that adds an address to the signed-in account. Blocking.
    pub fn add_email(&self, token: &str, email: &str) -> Result<(), String> {
        let email = email.trim().to_lowercase();
        if !valid_email(&email) {
            return Err("That is not an email address.".into());
        }
        let user = {
            let saved = self.saved.lock().unwrap();
            if saved.users.iter().any(|u| u.email.as_deref() == Some(email.as_str())) {
                return Err("Another account has that address.".into());
            }
            Self::user_of(&saved, token).ok_or("Sign in first.")?.id
        };
        self.may_mail(&email)?;
        let url = self.link_url(Purpose::AddEmail(user, email.clone()))?;
        self.send(&email, "Confirm your address for the shipyard", format!("Open this link to add this address to your shipyard account:\n\n{url}\n\nIt works once, for {LINK_MINUTES} minutes. If you did not ask for it, do nothing.\n"))
    }

    /// Uses a link up: the session it gives, or why not.
    pub fn follow_link(&self, token: &str) -> Result<String, String> {
        let purpose = {
            let mut live = self.live.lock().unwrap();
            match live.links.remove(&digest(token)) {
                Some((purpose, made)) if made.elapsed() < Duration::from_secs(LINK_MINUTES * 60) => purpose,
                _ => return Err(format!("That link was used already or is more than {LINK_MINUTES} minutes old. Ask for a new one.")),
            }
        };
        let mut saved = self.saved.lock().unwrap();
        let id = match purpose {
            Purpose::Player(player) => match saved.users.iter().find(|u| u.player.as_deref().is_some_and(|p| same_name(p, &player))) {
                Some(user) => user.id.clone(),
                None => {
                    let id = secret(8);
                    saved.users.push(User { id: id.clone(), email: None, password: None, player: Some(player.clone()), created: now() });
                    tracing::info!("account made for player {player}");
                    id
                }
            },
            Purpose::Email(email) => match saved.users.iter().find(|u| u.email.as_deref() == Some(email.as_str())).cloned() {
                Some(user) => {
                    self.may_enter(&saved, &user)?;
                    user.id
                }
                None => {
                    let id = secret(8);
                    saved.users.push(User { id: id.clone(), email: Some(email.clone()), password: None, player: None, created: now() });
                    tracing::info!("account made for {email}, no player yet");
                    id
                }
            },
            Purpose::AddEmail(user, email) => {
                if saved.users.iter().any(|u| u.email.as_deref() == Some(email.as_str())) {
                    return Err("Another account has that address by now.".into());
                }
                let found = saved.users.iter_mut().find(|u| u.id == user).ok_or("That account is gone.")?;
                found.email = Some(email);
                user
            }
        };
        Ok(self.session(&mut saved, &id))
    }

    /// A code for the signed-in account to type in the game, which makes the
    /// player who types it this account's player.
    pub fn link_code(&self, token: &str) -> Result<String, String> {
        let user = Self::user_of(&self.saved.lock().unwrap(), token).ok_or("Sign in first.")?;
        let mut live = self.live.lock().unwrap();
        live.codes.retain(|_, (id, made)| made.elapsed() < Duration::from_secs(LINK_MINUTES * 60) && *id != user.id);
        let fresh = code();
        live.codes.insert(fresh.clone(), (user.id, Instant::now()));
        Ok(fresh)
    }

    /// A code for a browser nobody is signed in on, and the secret that
    /// browser keeps: the player who types the code in the game is signed in
    /// on it. Nothing has to be copied out of the game this way.
    pub fn page_code(&self) -> (String, String) {
        let mut live = self.live.lock().unwrap();
        live.waiting.retain(|_, (_, made, _)| made.elapsed() < Duration::from_secs(LINK_MINUTES * 60));
        // Anybody can ask for these: the oldest go when there are too many.
        while live.waiting.len() >= MAX_WAITING {
            let Some(oldest) = live.waiting.iter().min_by_key(|(_, (_, made, _))| *made).map(|(code, _)| code.clone()) else { break };
            live.waiting.remove(&oldest);
        }
        let (fresh, browser) = (code(), secret(24));
        live.waiting.insert(fresh.clone(), (digest(&browser), Instant::now(), None));
        (fresh, browser)
    }

    /// For the browser a code was shown on: a session once a player typed
    /// the code in the game, None while nobody has, an error when the code
    /// is no more.
    pub fn claim(&self, browser: &str) -> Result<Option<String>, String> {
        let hash = digest(browser);
        let user = {
            let mut live = self.live.lock().unwrap();
            live.waiting.retain(|_, (_, made, _)| made.elapsed() < Duration::from_secs(LINK_MINUTES * 60));
            let Some(code) = live.waiting.iter().find(|(_, (b, _, _))| *b == hash).map(|(code, _)| code.clone()) else {
                return Err("That code is too old. Here is a new one.".into());
            };
            if live.waiting[&code].2.is_none() {
                return Ok(None);
            }
            live.waiting.remove(&code).and_then(|(_, _, user)| user).expect("checked above")
        };
        let mut saved = self.saved.lock().unwrap();
        if !saved.users.iter().any(|u| u.id == user) {
            return Err("That account is gone.".into());
        }
        Ok(Some(self.session(&mut saved, &user)))
    }

    /// A player typed the code of a sign-in page: they are who signs in there.
    fn typed_for_page(&self, player: &str, typed: &str) -> Option<String> {
        // In the order signing in takes the two.
        let mut saved = self.saved.lock().unwrap();
        let mut live = self.live.lock().unwrap();
        let waiting = live.waiting.get_mut(typed).filter(|(_, made, user)| user.is_none() && made.elapsed() < Duration::from_secs(LINK_MINUTES * 60))?;
        let id = match saved.users.iter().find(|u| u.player.as_deref().is_some_and(|p| same_name(p, player))) {
            Some(user) => user.id.clone(),
            None => {
                let id = secret(8);
                saved.users.push(User { id: id.clone(), email: None, password: None, player: Some(player.to_string()), created: now() });
                tracing::info!("account made for player {player}");
                self.store(&saved);
                id
            }
        };
        waiting.2 = Some(id);
        tracing::info!("player {player} signed a browser in with a code typed in the game");
        Some(format!("Signed in as {player}. The shipyard page in your browser goes on by itself."))
    }

    /// The game's agent says a player typed a code. What to tell the player.
    pub fn link_player(&self, player: &str, typed: &str) -> Result<String, String> {
        let typed = typed.trim().to_uppercase();
        if player.trim().is_empty() {
            return Err("No player was named.".into());
        }
        if let Some(said) = self.typed_for_page(player.trim(), &typed) {
            return Ok(said);
        }
        let user = {
            let mut live = self.live.lock().unwrap();
            match live.codes.remove(&typed) {
                Some((user, made)) if made.elapsed() < Duration::from_secs(LINK_MINUTES * 60) => user,
                _ => return Err(format!("That code is not known or is more than {LINK_MINUTES} minutes old. Get a new one on the shipyard page.")),
            }
        };
        let mut saved = self.saved.lock().unwrap();
        if let Some(other) = saved.users.iter().position(|u| u.id != user && u.player.as_deref().is_some_and(|p| same_name(p, player))) {
            // The player signed in from the game before: that account had
            // nothing but the player, and this one takes its place. One with
            // an address or a password of its own is somebody's, and stays.
            if saved.users[other].email.is_some() || saved.users[other].password.is_some() {
                return Err("You are linked to another shipyard account already. Sign in to that one, or ask an administrator to remove it.".into());
            }
            let gone = saved.users.remove(other).id;
            saved.sessions.retain(|s| s.user != gone);
        }
        let found = saved.users.iter_mut().find(|u| u.id == user).ok_or("That account is gone.")?;
        found.player = Some(player.to_string());
        self.store(&saved);
        tracing::info!("player {player} linked to account {user}");
        Ok("Linked. The shipyard page now knows you; go back to it.".into())
    }

    pub fn users(&self) -> Vec<UserInfo> {
        let saved = self.saved.lock().unwrap();
        saved
            .users
            .iter()
            .map(|u| UserInfo {
                id: u.id.clone(),
                email: u.email.clone(),
                admin: u.player.as_deref().is_some_and(|p| self.is_admin(p)),
                online: u.player.as_deref().is_some_and(|p| self.online(p)),
                faction: u.player.as_deref().and_then(|p| Self::faction_in(&saved.factions, p)).map(|f| f.name.clone()),
                designs: u.player.as_deref().map_or(0, |p| saved.owners.values().filter(|o| same_name(o, p)).count()),
                player: u.player.clone(),
            })
            .collect()
    }

    /// Removes an account and signs it out everywhere. Its player's designs
    /// stay that player's.
    pub fn remove_user(&self, id: &str) -> bool {
        let mut saved = self.saved.lock().unwrap();
        let before = saved.users.len();
        saved.users.retain(|u| u.id != id);
        saved.sessions.retain(|s| s.user != id);
        self.store(&saved);
        saved.users.len() != before
    }

    #[cfg(test)]
    pub fn last_mail(&self) -> Option<(String, String)> {
        self.live.lock().unwrap().outbox.last().cloned()
    }
}

/// The session cookie's value in a request's headers.
pub fn cookie_of(headers: &axum::http::HeaderMap) -> String {
    headers
        .get_all(axum::http::header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().strip_prefix(COOKIE)?.strip_prefix('='))
        .next()
        .unwrap_or("")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_shown_on_the_sign_in_page_and_typed_in_the_game_signs_that_browser_in() {
        let auth = auth("pagecode");
        let (code, browser) = auth.page_code();
        assert_eq!(auth.claim(&browser), Ok(None), "nobody typed it yet");
        assert!(auth.claim("somebody else's").is_err());
        let said = auth.link_player("Ana", &code.to_lowercase()).unwrap();
        assert!(said.contains("Ana"), "{said}");
        // Typed once: a second player cannot take the same page.
        assert!(auth.link_player("Bo", &code).is_err());
        let session = auth.claim(&browser).unwrap().expect("signed in");
        assert_eq!(auth.viewer(&session).map(|v| v.player), Ok("Ana".to_string()));
        assert!(auth.claim(&browser).is_err(), "it works once");
        // The same player again, on another browser: the same account.
        let (code, browser) = auth.page_code();
        auth.link_player("ana", &code).unwrap();
        assert!(auth.claim(&browser).unwrap().is_some());
        assert_eq!(auth.users().len(), 1);
    }

    fn auth(name: &str) -> Auth {
        let dir = std::env::temp_dir().join(format!("yard-auth-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Auth::open(&dir, AuthConfig { enabled: true, admins: vec!["Boss".into()], public_url: Some("http://yard.test".into()), mail: None })
    }

    fn token_of(url: &str) -> &str {
        url.rsplit('/').next().unwrap()
    }

    fn viewer(auth: &Auth, player: &str) -> Viewer {
        Viewer { user: String::new(), player: player.into(), admin: auth.is_admin(player) }
    }

    #[test]
    fn a_link_from_the_game_signs_the_player_in_once_and_a_password_works_while_they_are_online() {
        let auth = auth("link");
        let url = auth.player_link("Ana").unwrap();
        let session = auth.follow_link(token_of(&url)).unwrap();
        assert!(auth.follow_link(token_of(&url)).is_err(), "a link works once");
        let me = auth.me(&session);
        assert_eq!((me.signed_in, me.player.as_deref(), me.admin, me.has_password), (true, Some("Ana"), false, false));
        assert_eq!(auth.viewer(&session).unwrap().player, "Ana");
        assert!(auth.set_password(&session, "short").is_err());
        auth.set_password(&session, "long enough").unwrap();
        // Not in the game: the password alone is not enough.
        assert!(auth.sign_in("ana", "long enough").unwrap_err().contains("not in the game"));
        auth.heard(Presence { online: vec!["Ana".into()], factions: vec![] });
        let again = auth.sign_in("ana", "long enough").unwrap();
        assert_eq!(auth.viewer(&again).unwrap().player, "Ana");
        assert!(auth.sign_in("ana", "wrong").is_err());
        auth.sign_out(&again);
        assert_eq!(auth.viewer(&again), Err(false));
        // A second link is the same account.
        let more = auth.follow_link(token_of(&auth.player_link("ana").unwrap())).unwrap();
        assert!(auth.me(&more).has_password);
        assert_eq!(auth.users().len(), 1);
    }

    #[test]
    fn an_account_made_by_email_is_nobody_until_a_player_types_its_code_in_the_game() {
        let auth = auth("email");
        assert!(auth.email_link("not an address").is_err());
        auth.email_link("Ben@Example.com").unwrap();
        assert!(auth.email_link("ben@example.com").is_err(), "not twice in a minute");
        let (to, text) = auth.last_mail().unwrap();
        assert_eq!(to, "ben@example.com");
        let url = text.lines().find(|l| l.starts_with("http://yard.test/auth/link/")).unwrap();
        let session = auth.follow_link(token_of(url)).unwrap();
        assert_eq!(auth.viewer(&session), Err(true), "signed in, but no player");
        let code = auth.link_code(&session).unwrap();
        assert!(auth.link_player("Ben", "WRONG1").is_err());
        auth.link_player("Ben", &code.to_lowercase()).unwrap();
        assert!(auth.link_player("Eve", &code).is_err(), "a code works once");
        assert_eq!(auth.viewer(&session).unwrap().player, "Ben");
        // A player who had signed in from the game first: the email account takes that one's place.
        let first = auth.follow_link(token_of(&auth.player_link("Cy").unwrap())).unwrap();
        auth.live.lock().unwrap().mailed.clear();
        auth.email_link("cy@example.com").unwrap();
        let url = auth.last_mail().unwrap().1.lines().find(|l| l.starts_with("http://")).unwrap().to_string();
        let second = auth.follow_link(token_of(&url)).unwrap();
        auth.link_player("Cy", &auth.link_code(&second).unwrap()).unwrap();
        assert_eq!(auth.viewer(&first), Err(false));
        assert_eq!(auth.viewer(&second).unwrap().player, "Cy");
        assert_eq!(auth.users().len(), 2);
    }

    #[test]
    fn designs_are_seen_by_their_owner_the_owners_faction_and_administrators() {
        let auth = auth("access");
        auth.own("d1", "Ana");
        auth.heard(Presence { online: vec![], factions: vec![Faction { id: 7, name: "Reds".into(), members: vec!["ana".into(), "Ben".into()] }, Faction { id: 8, name: "Blues".into(), members: vec!["Cy".into()] }] });
        let of = |player: &str, design: &str| auth.access(Some(&viewer(&auth, player)), design);
        assert_eq!(of("Ana", "d1"), Access::Own);
        assert_eq!(of("Ben", "d1"), Access::Edit);
        assert_eq!(of("Cy", "d1"), Access::None);
        assert_eq!(of("Boss", "d1"), Access::Own);
        assert_eq!(of("Ana", "nobodys"), Access::None);
        assert_eq!(of("Boss", "nobodys"), Access::Own);
        assert_eq!(auth.access(None, "d1"), Access::Own, "accounts off: everything");
        auth.set_settings(Settings { faction_edit: false, see_all: true, unowned_see: true, ..Settings::default() });
        assert_eq!(of("Ben", "d1"), Access::See);
        assert_eq!(of("Cy", "d1"), Access::See);
        assert_eq!(of("Cy", "nobodys"), Access::See);
        // Ben leaves the faction in the game: the next report takes the access away.
        auth.set_settings(Settings::default());
        auth.heard(Presence { online: vec![], factions: vec![Faction { id: 7, name: "Reds".into(), members: vec!["Ana".into()] }] });
        assert_eq!(of("Ben", "d1"), Access::None);
        assert_eq!(auth.faction_of("ANA").unwrap().name, "Reds");
    }

    #[test]
    fn administrators_set_the_mail_server_on_the_page_and_its_password_is_never_shown() {
        let auth = auth("mail");
        assert!(!auth.mail_view().on && !auth.me("").mail);
        let change = |host: &str, password: &str| yard_core::api::MailChange { host: host.into(), port: 0, user: "yard".into(), password: password.into(), from: "Shipyard <yard@example.com>".into() };
        assert!(auth.set_mail(change("", "pw")).is_err());
        assert!(auth.set_mail(yard_core::api::MailChange { from: "nobody".into(), ..change("smtp.example.com", "pw") }).is_err());
        auth.set_mail(change("smtp.example.com", "s3cret")).unwrap();
        let view = auth.mail_view();
        assert_eq!((view.on, view.from_config, view.host.as_str(), view.port, view.has_password), (true, false, "smtp.example.com", 587, true));
        assert!(!serde_json::to_string(&view).unwrap().contains("s3cret"));
        assert!(auth.me("").mail, "the sign-in page offers email now");
        // An empty password keeps the one there is; and it all comes back after a restart.
        auth.set_mail(change("mail.example.com", "")).unwrap();
        let again = Auth::open(auth.file.parent().unwrap(), auth.config.clone());
        assert_eq!(again.mail().unwrap(), MailConfig { host: "mail.example.com".into(), port: 587, user: Some("yard".into()), password: Some("s3cret".into()), from: "Shipyard <yard@example.com>".into() });
        again.clear_mail();
        assert!(again.mail().is_none());
    }

    #[test]
    fn what_is_saved_comes_back_and_holds_no_password_or_session_in_the_clear() {
        let auth = auth("saved");
        let session = auth.follow_link(token_of(&auth.player_link("Ana").unwrap())).unwrap();
        auth.set_password(&session, "a fine password").unwrap();
        auth.own("d1", "Ana");
        let text = std::fs::read_to_string(&auth.file).unwrap();
        assert!(!text.contains("a fine password") && !text.contains(&session));
        let again = Auth::open(auth.file.parent().unwrap(), auth.config.clone());
        assert_eq!(again.viewer(&session).unwrap().player, "Ana");
        assert_eq!(again.owner("d1").as_deref(), Some("Ana"));
    }
}
