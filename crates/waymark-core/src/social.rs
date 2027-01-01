//! Waymark accounts and friends. An account is a username and a password on a
//! small hosted database, with no email address. It has nothing to do with the
//! Minecraft sign-in in `auth.rs`, and nothing from that is ever sent here.
//!
//! The server only offers named functions that act as the signed-in player, and a
//! folder of files for shared instances, so `supabase/migrations` is the place to
//! look for what a player can do.

use std::path::Path;
use std::time::{Duration, Instant};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

use crate::Core;
use crate::brand::{FRIENDS_KEY, FRIENDS_URL, KEYCHAIN_SERVICE};
use crate::error::{Error, Result};
use crate::share::SharedResult;

/// Where the files of shared instances are.
const BUCKET: &str = "shared";

/// Tokens are renewed this long before they run out.
const TOKEN_MARGIN: Duration = Duration::from_secs(60);
const ACCOUNT_DOMAIN: &str = "users.waymark.invalid";
const UNAVAILABLE: &str = "Friends aren't available right now";
/// Holds the hash of the share code an instance was made from to join a friend.
const JOINED_MARKER: &str = ".waymarks/joined-from";

/// Who's signed in. The access token only lives in memory.
#[derive(Clone)]
pub(crate) struct Login {
    access: String,
    expires: Instant,
    username: String,
}

#[derive(Deserialize)]
struct Tokens {
    access_token: String,
    refresh_token: String,
    expires_in: u64,
    user: TokenUser,
}

#[derive(Deserialize)]
struct TokenUser {
    user_metadata: TokenMetadata,
}

#[derive(Deserialize)]
struct TokenMetadata {
    username: String,
}

#[derive(Default, Deserialize)]
struct ServerError {
    #[serde(default)]
    message: String,
    #[serde(default)]
    error: String,
    #[serde(default)]
    error_code: String,
}

impl ServerError {
    /// Whether the saved sign-in is really over: the account is gone, or it was
    /// signed out from somewhere else.
    fn ends_session(&self) -> bool {
        const OVER: [&str; 6] = [
            "refresh_token_not_found",
            "refresh_token_already_used",
            "session_not_found",
            "session_expired",
            "user_not_found",
            "user_banned",
        ];
        OVER.contains(&self.error_code.as_str()) || self.error == "invalid_grant"
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Friend {
    pub id: String,
    pub username: String,
    #[serde(deserialize_with = "known_online")]
    pub online: bool,
    pub last_seen: Option<String>,
    pub playing: Option<String>,
    /// A server they've opened to their friends.
    #[serde(default)]
    pub hosting: Option<FriendHost>,
}

/// The server has no answer for a new account that hasn't been around yet.
fn known_online<'de, D: serde::Deserializer<'de>>(from: D) -> std::result::Result<bool, D::Error> {
    Ok(Option::<bool>::deserialize(from)?.unwrap_or_default())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FriendHost {
    pub title: String,
    pub address: String,
}

/// A friend request, or someone blocked.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OtherPlayer {
    pub id: String,
    pub username: String,
}

/// An instance a friend sent.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedByFriend {
    pub id: String,
    pub name: String,
    pub from: String,
    pub at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FriendOverview {
    pub username: String,
    pub show_status: bool,
    pub friends: Vec<Friend>,
    pub incoming: Vec<OtherPlayer>,
    pub outgoing: Vec<OtherPlayer>,
    pub blocked: Vec<OtherPlayer>,
    pub shares: Vec<SharedByFriend>,
}

/// A shared instance's current file.
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct SharedFile {
    pub file: String,
    pub sha256: String,
    pub revision: u32,
    pub owner: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SharedMember {
    pub id: String,
    pub username: String,
    /// False until they accept.
    pub joined: bool,
}

/// One the player shares.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OwnedShare {
    pub id: String,
    pub name: String,
    pub revision: u32,
    pub updated_at: String,
    pub members: Vec<SharedMember>,
}

/// One that's shared with the player.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JoinedShare {
    pub id: String,
    pub name: String,
    pub owner: String,
    pub owner_id: String,
    pub minecraft: String,
    pub loader: String,
    pub revision: u32,
    pub updated_at: String,
    /// False while it's only an invitation.
    pub accepted: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SharedOverview {
    pub owned: Vec<OwnedShare>,
    pub joined: Vec<JoinedShare>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InviteCode {
    pub code: String,
    pub expires_at: String,
}

/// The friends server. A development build can be pointed at one on this computer.
fn server() -> String {
    if cfg!(debug_assertions)
        && let Ok(local) = std::env::var("WAYMARK_FRIENDS_URL")
        && local.starts_with("http://127.0.0.1:")
    {
        return local;
    }
    FRIENDS_URL.to_string()
}

pub const fn friends_available() -> bool {
    !FRIENDS_URL.is_empty()
}

/// Sign-in goes by email underneath, so each username has an address of its own
/// that can never receive anything.
fn account_address(username: &str) -> String {
    format!("{}@{ACCOUNT_DOMAIN}", username.trim().to_lowercase())
}

fn valid_username(username: &str) -> bool {
    (3..=16).contains(&username.len())
        && username
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// What the server's short codes mean to a player.
fn explain(code: &str) -> String {
    match code {
        "no_such_player" => "There's nobody with that username",
        "not_friends" => "You can only send that to a friend",
        "too_many_requests" => "You have too many friend requests waiting",
        "too_many_shares" => "You've sent too many instances today",
        "too_many_signups" => "Too many accounts were made from here. Try again in an hour",
        "username_taken" => "That username is taken",
        "bad_username" => "Usernames are 3 to 16 letters, numbers or underscores",
        "no_access" => "This isn't shared with you any more",
        "too_many_shared" => "You can share up to 10 instances. Stop sharing one first",
        "too_many_uploads" => "You've sent too many versions today. Try again tomorrow",
        "too_much_shared" => "Your shared instances take up too much space. Stop sharing one first",
        "shared_full" => "That shared instance is full. It can have 50 players",
        "too_many_tries" => "Too many codes tried. Try again in an hour",
        "too_many_reports" => "You've sent too many reports today",
        "bad_password" => "Passwords need at least 8 characters",
        _ => UNAVAILABLE,
    }
    .to_string()
}

impl Core {
    /// Kept per data folder, so a test copy can't sign the real one out.
    fn friends_keychain(&self) -> Result<keyring::Entry> {
        let folder = blake3::hash(self.paths.root().to_string_lossy().as_bytes()).to_hex();
        keyring::Entry::new(KEYCHAIN_SERVICE, &format!("friends:{}", &folder[..16]))
            .map_err(|error| Error::Auth(error.to_string()))
    }

    async fn store_tokens(&self, tokens: Tokens) -> Result<Login> {
        self.friends_keychain()?
            .set_password(&tokens.refresh_token)
            .map_err(|error| Error::Auth(error.to_string()))?;
        let login = Login {
            access: tokens.access_token,
            expires: Instant::now()
                + Duration::from_secs(tokens.expires_in).saturating_sub(TOKEN_MARGIN),
            username: tokens.user.user_metadata.username,
        };
        *self.login.lock().await = Some(login.clone());
        Ok(login)
    }

    async fn token_request(&self, grant: &str, body: Value) -> Result<reqwest::Response> {
        Ok(self
            .net
            .client()
            .post(format!("{}/auth/v1/token", server()))
            .query(&[("grant_type", grant)])
            .header("apikey", FRIENDS_KEY)
            .json(&body)
            .send()
            .await?)
    }

    /// The signed-in player, renewing the token if it's run out.
    async fn login(&self) -> Result<Option<Login>> {
        if let Some(login) = self.login.lock().await.clone()
            && login.expires > Instant::now()
        {
            return Ok(Some(login));
        }
        let entry = self.friends_keychain()?;
        let Ok(refresh) = entry.get_password() else {
            return Ok(None);
        };
        let response = self
            .token_request("refresh_token", json!({ "refresh_token": refresh }))
            .await?;
        if !response.status().is_success() {
            let refused = response.status().is_client_error();
            let error: ServerError = response.json().await.unwrap_or_default();
            if !(refused && error.ends_session()) {
                // Too many requests, or a problem at their end. Signing out over that
                // could lose an account for good, since a password can't be reset.
                return Err(Error::Other(UNAVAILABLE.to_string()));
            }
            let _ = entry.delete_credential();
            *self.login.lock().await = None;
            return Ok(None);
        }
        let tokens: Tokens = response.json().await?;
        Ok(Some(self.store_tokens(tokens).await?))
    }

    async fn call_value(&self, function: &str, arguments: Value) -> Result<Value> {
        let Some(login) = self.login().await? else {
            return Err(Error::Auth(
                "Sign in to your Waymark Launcher account first".into(),
            ));
        };
        let response = self
            .net
            .client()
            .post(format!("{}/rest/v1/rpc/{function}", server()))
            .header("apikey", FRIENDS_KEY)
            .bearer_auth(login.access)
            .json(&arguments)
            .send()
            .await?;
        let status = response.status();
        let text = response.text().await?;
        if !status.is_success() {
            let error: Option<ServerError> = serde_json::from_str(&text).ok();
            return Err(Error::Other(explain(
                error.as_ref().map_or("", |error| error.message.as_str()),
            )));
        }
        Ok(if text.is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&text)?
        })
    }

    async fn call<T: DeserializeOwned>(&self, function: &str, arguments: Value) -> Result<T> {
        Ok(serde_json::from_value(
            self.call_value(function, arguments).await?,
        )?)
    }

    /// The signed-in username, if there is one.
    pub async fn friend_account(&self) -> Result<Option<String>> {
        Ok(self.login().await?.map(|login| login.username))
    }

    pub async fn friend_sign_in(&self, username: &str, password: &str) -> Result<String> {
        let response = self
            .token_request(
                "password",
                json!({ "email": account_address(username), "password": password }),
            )
            .await?;
        if !response.status().is_success() {
            let wrong = response.status() == reqwest::StatusCode::BAD_REQUEST;
            return Err(Error::Auth(if wrong {
                "That username or password isn't right".into()
            } else {
                UNAVAILABLE.to_string()
            }));
        }
        let tokens: Tokens = response.json().await?;
        Ok(self.store_tokens(tokens).await?.username)
    }

    pub async fn friend_sign_up(&self, username: &str, password: &str) -> Result<String> {
        let username = username.trim();
        if !valid_username(username) {
            return Err(Error::Auth(explain("bad_username")));
        }
        let response = self
            .net
            .client()
            .post(format!("{}/functions/v1/create-account", server()))
            .header("apikey", FRIENDS_KEY)
            .bearer_auth(FRIENDS_KEY)
            .json(&json!({ "username": username, "password": password }))
            .send()
            .await?;
        if !response.status().is_success() {
            let error: Option<ServerError> = response.json().await.ok();
            return Err(Error::Auth(explain(
                error.as_ref().map_or("", |error| error.error.as_str()),
            )));
        }
        self.friend_sign_in(username, password).await
    }

    pub async fn friend_sign_out(&self) -> Result<()> {
        if let Ok(Some(login)) = self.login().await {
            let _ = self
                .net
                .client()
                .post(format!("{}/auth/v1/logout", server()))
                .header("apikey", FRIENDS_KEY)
                .bearer_auth(login.access)
                .send()
                .await;
        }
        let _ = self.friends_keychain()?.delete_credential();
        *self.login.lock().await = None;
        Ok(())
    }

    /// Removes the account, its friends and anything sent to it, for good.
    pub async fn friend_delete_account(&self) -> Result<()> {
        // Files don't go with the account, so what it shares is taken down first. A
        // server without shared instances has none.
        if let Ok(shared) = self.shared_overview().await {
            for owned in shared.owned {
                self.stop_sharing(&owned.id).await?;
            }
        }
        self.call_value("delete_account", json!({})).await?;
        let _ = self.friends_keychain()?.delete_credential();
        *self.login.lock().await = None;
        Ok(())
    }

    pub async fn friend_overview(&self) -> Result<FriendOverview> {
        self.call("friend_overview", json!({})).await
    }

    pub async fn friend_request(&self, username: &str) -> Result<()> {
        self.call_value("request_friend", json!({ "target": username.trim() }))
            .await
            .map(drop)
    }

    pub async fn friend_respond(&self, request: &str, accept: bool) -> Result<()> {
        self.call_value(
            "respond_friend",
            json!({ "request": request, "accept": accept }),
        )
        .await
        .map(drop)
    }

    pub async fn friend_remove(&self, other: &str) -> Result<()> {
        self.call_value("remove_friend", json!({ "other": other }))
            .await
            .map(drop)
    }

    pub async fn friend_block(&self, other: &str) -> Result<()> {
        self.call_value("block_player", json!({ "other": other }))
            .await
            .map(drop)
    }

    pub async fn friend_unblock(&self, other: &str) -> Result<()> {
        self.call_value("unblock_player", json!({ "other": other }))
            .await
            .map(drop)
    }

    pub async fn friend_show_status(&self, shown: bool) -> Result<()> {
        self.call_value("set_show_status", json!({ "shown": shown }))
            .await
            .map(drop)
    }

    /// Tells friends this player is around, and what they're playing. Does
    /// nothing unless someone is signed in.
    pub async fn friend_heartbeat(&self) -> Result<()> {
        if !friends_available() || self.login().await?.is_none() {
            return Ok(());
        }
        let running: Vec<String> = self
            .games
            .lock()
            .expect("game list poisoned")
            .keys()
            .cloned()
            .collect();
        let playing = running
            .iter()
            .find_map(|id| self.instance(id).ok())
            .map(|instance| instance.name);
        self.call_value("heartbeat", json!({ "now_playing": playing }))
            .await
            .map(drop)?;
        self.renew_open_host().await;
        self.tell_friends_about_host().await;
        Ok(())
    }

    /// Only speaks up when something changed. A server without this function yet
    /// just means friends can't see the host, so that isn't worth stopping for.
    async fn tell_friends_about_host(&self) {
        let open = self.open_host.lock().expect("open host poisoned").clone();
        let state = open
            .as_ref()
            .map(|open| format!("{}|{}", open.address, open.title));
        if *self.told_friends.lock().expect("told friends poisoned") == state {
            return;
        }
        let body = match &open {
            Some(open) => {
                json!({ "title": open.title, "address": open.address, "code": open.code })
            }
            None => json!({ "title": null, "address": null, "code": null }),
        };
        if self.call_value("set_hosting", body).await.is_ok() {
            *self.told_friends.lock().expect("told friends poisoned") = state;
        }
    }

    /// Gets ready to join a friend's server: their instance if it's new here, or the
    /// copy from last time. The address comes back so the caller can start the game.
    pub async fn friend_join(&self, friend: &str) -> Result<SharedResult> {
        let code: Option<String> = self
            .call("hosting_code", json!({ "friend": friend }))
            .await?;
        let code = code.ok_or_else(|| Error::NotFound("that server".into()))?;
        let key = hex::encode(Sha256::digest(code.as_bytes()));
        for entry in self.library()? {
            let marker = self.paths.instance(&entry.instance.id).join(JOINED_MARKER);
            if std::fs::read_to_string(marker).is_ok_and(|found| found == key) {
                return Ok(SharedResult {
                    instance: entry.instance,
                    failed: Vec::new(),
                });
            }
        }
        let result = self.install_share(&code).await?;
        let marker = self.paths.instance(&result.instance.id).join(JOINED_MARKER);
        if let Some(folder) = marker.parent() {
            std::fs::create_dir_all(folder)?;
        }
        std::fs::write(marker, key)?;
        Ok(result)
    }

    /// Sends an instance to a friend, and says what couldn't travel with it.
    pub async fn friend_send_instance(&self, friend: &str, instance: &str) -> Result<Vec<String>> {
        let share = self.share_code(instance)?;
        let name = self.instance(instance)?.name;
        self.call_value(
            "send_share",
            json!({ "friend": friend, "title": name, "share_code": share.code }),
        )
        .await?;
        Ok(share.left_out)
    }

    pub async fn friend_install_share(&self, share: &str) -> Result<SharedResult> {
        let code: Option<String> = self.call("share_code", json!({ "share": share })).await?;
        let code = code.ok_or_else(|| Error::NotFound("that shared instance".into()))?;
        let result = self.install_share(&code).await?;
        self.friend_drop_share(share).await?;
        Ok(result)
    }

    /// The instances the player shares, and the ones shared with them.
    pub async fn shared_overview(&self) -> Result<SharedOverview> {
        self.call("shared_overview", json!({})).await
    }

    pub(crate) async fn shared_file(&self, shared: &str) -> Result<SharedFile> {
        self.call("shared_file", json!({ "shared": shared })).await
    }

    pub(crate) async fn share_start(&self, name: &str) -> Result<String> {
        self.call("share_start", json!({ "title": name })).await
    }

    pub(crate) async fn share_stop(&self, shared: &str) -> Result<()> {
        self.call_value("share_stop", json!({ "shared": shared }))
            .await
            .map(drop)
    }

    pub(crate) async fn share_accept(&self, shared: &str) -> Result<()> {
        self.call_value("share_accept", json!({ "shared": shared }))
            .await
            .map(drop)
    }

    pub(crate) async fn share_leave(&self, shared: &str) -> Result<()> {
        self.call_value("share_leave", json!({ "shared": shared }))
            .await
            .map(drop)
    }

    pub async fn share_invite(&self, shared: &str, friend: &str) -> Result<()> {
        self.call_value(
            "share_invite",
            json!({ "shared": shared, "friend": friend }),
        )
        .await
        .map(drop)
    }

    pub async fn share_remove(&self, shared: &str, member: &str) -> Result<()> {
        self.call_value(
            "share_remove",
            json!({ "shared": shared, "member": member }),
        )
        .await
        .map(drop)
    }

    /// A code that lets anyone who has it ask to join, in place of the last one.
    pub async fn share_make_code(&self, shared: &str, days: u32, uses: u32) -> Result<InviteCode> {
        self.call(
            "share_make_code",
            json!({ "shared": shared, "days": days, "uses": uses }),
        )
        .await
    }

    /// The shared instance a code is for, now open to this player.
    pub async fn share_use_code(&self, code: &str) -> Result<String> {
        let code: String = code
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .map(|c| c.to_ascii_uppercase())
            .collect();
        let shared: Option<String> = self
            .call("share_use_code", json!({ "given": code }))
            .await?;
        shared.ok_or_else(|| {
            Error::Other(
                "That code doesn't work. It may have run out, so ask for a new one.".into(),
            )
        })
    }

    pub async fn share_report(&self, shared: &str, why: &str) -> Result<()> {
        self.call_value("share_report", json!({ "shared": shared, "why": why }))
            .await
            .map(drop)
    }

    async fn stored(&self, method: reqwest::Method, path: &str) -> Result<reqwest::RequestBuilder> {
        let login = self
            .login()
            .await?
            .ok_or_else(|| Error::Auth("Sign in to your Waymark Launcher account first".into()))?;
        // The server makes these up from ids, and they go straight into an address.
        if !path
            .bytes()
            .all(|b| b.is_ascii_hexdigit() || b == b'-' || b == b'/')
        {
            return Err(Error::Other(UNAVAILABLE.to_string()));
        }
        let place = if method == reqwest::Method::GET {
            "object/authenticated"
        } else {
            "object"
        };
        Ok(self
            .net
            .client()
            .request(
                method,
                format!("{}/storage/v1/{place}/{BUCKET}/{path}", server()),
            )
            .header("apikey", FRIENDS_KEY)
            .bearer_auth(login.access))
    }

    /// Uploads a version and makes it the current one.
    pub(crate) async fn upload_shared(
        &self,
        shared: &str,
        sha256: &str,
        file: &Path,
        (name, minecraft, loader): (&str, &str, &str),
    ) -> Result<u32> {
        self.clear_shared_leftovers().await;
        let path: String = self
            .call("share_upload", json!({ "shared": shared, "hash": sha256 }))
            .await?;
        let size = tokio::fs::metadata(file).await?.len();
        let response = self
            .stored(reqwest::Method::POST, &path)
            .await?
            .header(reqwest::header::CONTENT_TYPE, "application/zip")
            .header(reqwest::header::CONTENT_LENGTH, size)
            .body(tokio::fs::File::open(file).await?)
            .send()
            .await?;
        if !response.status().is_success() {
            tracing::warn!(status = %response.status(), "a shared instance didn't upload");
            return Err(Error::Other(UNAVAILABLE.to_string()));
        }
        self.call(
            "share_publish",
            json!({ "path": path, "title": name, "game": minecraft, "with_loader": loader }),
        )
        .await
    }

    pub(crate) async fn download_shared(&self, path: &str, target: &Path, most: u64) -> Result<()> {
        let mut response = self
            .stored(reqwest::Method::GET, path)
            .await?
            .send()
            .await?;
        if !response.status().is_success() {
            return Err(Error::Other(explain("no_access")));
        }
        let mut file = tokio::fs::File::create(target).await?;
        let mut left = most;
        while let Some(chunk) = response.chunk().await? {
            left = left
                .checked_sub(chunk.len() as u64)
                .ok_or_else(|| Error::Other("That shared instance is too big.".into()))?;
            file.write_all(&chunk).await?;
        }
        file.flush().await?;
        Ok(())
    }

    /// Takes down versions nobody can reach any more. Any that stay are tried again
    /// the next time something is sent.
    pub(crate) async fn clear_shared_leftovers(&self) {
        let paths: Vec<String> = match self.call("share_leftovers", json!({})).await {
            Ok(paths) => paths,
            Err(_) => return,
        };
        for path in paths {
            if let Ok(request) = self.stored(reqwest::Method::DELETE, &path).await {
                let _ = request.send().await;
            }
        }
    }

    pub async fn friend_drop_share(&self, share: &str) -> Result<()> {
        self.call_value("drop_share", json!({ "share": share }))
            .await
            .map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usernames_are_short_and_plain() {
        assert!(
            valid_username("Steve_123")
                && valid_username("abc")
                && valid_username("abcdefghijklmnop")
        );
        assert!(!valid_username("ab") && !valid_username("abcdefghijklmnopq"));
        assert!(
            !valid_username("two words") && !valid_username("nöpe") && !valid_username("a@b.com")
        );
    }

    #[test]
    fn each_username_has_one_address() {
        assert_eq!(account_address("  Steve "), account_address("steve"));
        assert!(account_address("steve").ends_with(".invalid"));
    }

    #[test]
    fn server_codes_become_sentences() {
        assert_eq!(
            explain("no_such_player"),
            "There's nobody with that username"
        );
        assert_eq!(explain("something new"), UNAVAILABLE);
    }

    #[test]
    fn reads_what_the_server_sends() {
        let overview: FriendOverview = serde_json::from_value(json!({
            "username": "Steve",
            "showStatus": true,
            "friends": [{ "id": "1", "username": "Alex", "online": true, "lastSeen": null, "playing": "Vanilla" },
                { "id": "4", "username": "New", "online": null, "lastSeen": null, "playing": null }],
            "incoming": [{ "id": "2", "username": "Sam" }],
            "outgoing": [],
            "blocked": [],
            "shares": [{ "id": "3", "name": "Pack", "from": "Alex", "at": "2026-11-01T10:00:00Z" }],
        }))
        .unwrap();
        assert_eq!(overview.friends[0].playing.as_deref(), Some("Vanilla"));
        assert_eq!(overview.shares[0].from, "Alex");
        assert!(overview.friends[0].online && !overview.friends[1].online);
    }
}
