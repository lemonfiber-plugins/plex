//! A key for an app on Plex: a managed account in the Plex Home of the account that claimed
//! Plex, titled for the app and shared every library, whose token is the key (ARCH-R370).
//! Plex keeps no key of its own, so every step is asked of plex.tv with the token Plex keeps
//! for the claiming account, and the adapter holds nothing between calls.

use async_trait::async_trait;
use lemonfiber_adapter_kit::endpoint::form_encoded;
use lemonfiber_ports::http::{Method, Response};
use lemonfiber_ports::service::{AppKeys, Astray, Dated, Failure, OutsideAccount, OutsideServer};
use quick_xml::events::Event;
use quick_xml::{Reader, XmlVersion};
use serde::Deserialize;

use super::{preferences, Plex, IDENTITY};

mod kept;

pub(super) use kept::Kept;

pub(super) const HOME_USERS: &str = "/api/home/users";

pub(super) const WHO: &str = "/api/v2/user";

pub(super) const SECTIONS: &str = "/library/sections";

/// What every app's name, and so every account an app's key is titled with, starts with.
pub(super) const TITLED: &str = "lemonfiber-";

const ACCOUNT: &str = "User";

/// How plex.tv flags a Home account as managed, or as its administrator.
pub(super) const FLAGGED: &str = "1";

const SWITCHED: &str = "authenticationToken";

const JSON: &str = "application/json";

const REFUSED_THE_TOKEN: u16 = 401;

/// Where in Plex a managed account is removed, as its own screens name it.
const REMOVED_IN: &str =
    "Settings, Plex Home, in Plex Web signed in as the account that claimed Plex";

/// The longest app name a title is made from.
const LONGEST_APP: usize = 40;

/// One account of the claiming account's Plex Home.
#[derive(Debug, Clone, PartialEq, Eq)]
struct HomeUser {
    id: String,
    title: String,
    uuid: String,
    username: String,
    /// Whether it is a managed account and no administrator: one the claiming account
    /// made, which signs in to plex.tv as nobody else.
    managed: bool,
}

#[derive(Deserialize)]
struct Who {
    id: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Served {
    machine_identifier: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Listed {
    friendly_name: String,
    machine_identifier: String,
}

/// Plex's root, where it says the name plex.tv lists it under and which server it is.
const ROOT: &str = "/";

/// The servers plex.tv lists for the claiming account, by the identifier Plex presents.
pub(super) const SERVERS: &str = "/api/servers";

/// What plex.tv calls one of a server's libraries.
const SECTION: &str = "Section";

/// The title of the account an app's key is: the app's name, where it is one lowercase word
/// of letters, digits and `-` starting with [`TITLED`].
fn titled(app: &str) -> Option<String> {
    (app.len() > TITLED.len()
        && app.len() <= LONGEST_APP
        && app.starts_with(TITLED)
        && app
            .bytes()
            .all(|mark| mark.is_ascii_lowercase() || mark.is_ascii_digit() || mark == b'-'))
    .then(|| app.to_owned())
}

/// The values of each of `names` on every element named `element` in `xml`, in order.
pub(super) fn attributes(xml: &str, element: &str, names: &[&str]) -> Vec<Vec<Option<String>>> {
    let mut reader = Reader::from_str(xml);
    let mut found = Vec::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(tag) | Event::Empty(tag)) if tag.name().as_ref() == element => {
                let read: Vec<(String, String)> = tag
                    .attributes()
                    .filter_map(Result::ok)
                    .filter_map(|attribute| {
                        let value = attribute.normalized_value(XmlVersion::default()).ok()?;
                        Some((attribute.key.as_ref().to_owned(), value.into_owned()))
                    })
                    .collect();
                found.push(
                    names
                        .iter()
                        .map(|name| {
                            read.iter()
                                .find(|(key, _)| key == name)
                                .map(|(_, value)| value.clone())
                        })
                        .collect(),
                );
            }
            Ok(Event::Eof) | Err(_) => return found,
            Ok(_) => {}
        }
    }
}

/// The accounts of the Plex Home `xml` lists.
fn home_users(xml: &str) -> Vec<HomeUser> {
    attributes(
        xml,
        ACCOUNT,
        &["id", "title", "restricted", "admin", "uuid", "username"],
    )
    .into_iter()
    .filter_map(|read| match read.as_slice() {
        [Some(id), Some(title), restricted, admin, uuid, username] if super::an_id(id) => {
            Some(HomeUser {
                id: id.clone(),
                title: title.clone(),
                uuid: uuid.clone().unwrap_or_default(),
                username: username.clone().unwrap_or_default(),
                managed: restricted.as_deref() == Some(FLAGGED)
                    && admin.as_deref() != Some(FLAGGED),
            })
        }
        _ => None,
    })
    .collect()
}

/// The token `xml`, plex.tv's answer to switching to an account, names.
fn switched_token(xml: &str) -> Option<String> {
    let mut reader = Reader::from_str(xml);
    loop {
        match reader.read_event() {
            Ok(Event::Start(tag) | Event::Empty(tag)) => {
                return tag
                    .attributes()
                    .filter_map(Result::ok)
                    .find(|attribute| attribute.key.as_ref() == SWITCHED)
                    .and_then(|attribute| attribute.normalized_value(XmlVersion::default()).ok())
                    .map(|value| value.trim().to_owned())
                    .filter(|token| lemonfiber_adapter_kit::credential::spelled_as_a_key(token));
            }
            Ok(Event::Eof) | Err(_) => return None,
            Ok(_) => {}
        }
    }
}

impl Plex {
    /// The identifier Plex presents to plex.tv, which plex.tv is asked as.
    pub(super) async fn presenting(&self) -> Result<String, Failure> {
        self.preferences()
            .await?
            .as_deref()
            .and_then(preferences::client)
            .ok_or_else(|| {
                self.endpoint
                    .refused("Plex's preferences name no identifier for plex.tv")
            })
    }

    /// plex.tv's answer to `method` at `path`, asked as Plex with `token`.
    pub(super) async fn at_plex_tv(
        &self,
        method: Method,
        path: &str,
        token: &str,
        body: Option<String>,
    ) -> Result<Response, Failure> {
        let typed: &[(&str, &str)] = if body.is_some() {
            &[(super::CONTENT_TYPE, JSON)]
        } else {
            &[]
        };
        self.asked_of_plex_tv(method, path, token, typed, body)
            .await
    }

    /// plex.tv's answer to `method` at `path` as the claiming account, refused where it
    /// is not a success.
    pub(super) async fn as_owner(
        &self,
        method: Method,
        path: &str,
        body: Option<String>,
    ) -> Result<Response, Failure> {
        let token = self.admin_token().await?;
        let response = self.at_plex_tv(method, path, &token, body).await?;
        if response.is_success() {
            Ok(response)
        } else {
            Err(self.accounts.refusal(&response))
        }
    }

    /// Every managed account of the claiming account's Plex Home.
    async fn home(&self) -> Result<Vec<HomeUser>, Failure> {
        let response = self.as_owner(Method::Get, HOME_USERS, None).await?;
        Ok(home_users(&response.body))
    }

    /// Where the accounts made as apps' keys are kept, refused where nothing keeps them.
    pub(super) fn kept(&self) -> Result<&Kept, Failure> {
        self.kept.as_ref().ok_or_else(|| {
            self.accounts
                .refused("this adapter keeps no record of the accounts it makes")
        })
    }

    /// What reading or writing the record of the accounts made came to, as a failure.
    pub(super) fn unkept(&self, why: &str) -> Failure {
        self.accounts.refused(why)
    }

    /// The managed accounts of the Home titled for `app` that this adapter made for it.
    async fn made_for(&self, app: &str) -> Result<Vec<HomeUser>, Failure> {
        let title = titled(app).ok_or_else(|| Self::not_an_app(app))?;
        let home = self.home().await?;
        let made = self
            .kept()?
            .read()
            .map_err(|why| self.unkept(&why))?
            .of(app);
        Ok(home
            .into_iter()
            .filter(|user| user.managed && user.title == title && made.contains(&user.id))
            .collect())
    }

    /// The managed accounts of the Home titled for `app` that this adapter has no record of
    /// making, for any app.
    async fn not_made_for(&self, app: &str) -> Result<Vec<HomeUser>, Failure> {
        let title = titled(app).ok_or_else(|| Self::not_an_app(app))?;
        let home = self.home().await?;
        let made = self.kept()?.read().map_err(|why| self.unkept(&why))?;
        Ok(home
            .into_iter()
            .filter(|user| user.managed && user.title == title && !made.holds(&user.id))
            .collect())
    }

    /// Whether Plex refuses `key`: true where it answers that it does not take it, false
    /// where it serves it, and a failure for anything else.
    async fn server_refuses(&self, key: &str) -> Result<bool, Failure> {
        let response = self
            .endpoint
            .send(&self.request(Method::Get, SECTIONS, Some(key)))
            .await?;
        if response.status == REFUSED_THE_TOKEN {
            return Ok(true);
        }
        self.endpoint.expect_success(&response).map(|()| false)
    }

    /// The token of the Home account `id`, switched to as the claiming account.
    pub(super) async fn switched_to(&self, id: &str) -> Result<String, Failure> {
        let response = self
            .as_owner(Method::Post, &format!("{HOME_USERS}/{id}/switch"), None)
            .await?;
        switched_token(&response.body).ok_or_else(|| {
            self.accounts
                .refused("plex.tv switched to the account and answered no token")
        })
    }

    /// The account plex.tv answers `token` as, or none where it refuses the token.
    pub(super) async fn whose(&self, token: &str) -> Result<Option<String>, Failure> {
        let response = self.at_plex_tv(Method::Get, WHO, token, None).await?;
        if response.status == REFUSED_THE_TOKEN {
            return Ok(None);
        }
        if !response.is_success() {
            return Err(self.accounts.refusal(&response));
        }
        let who: Who = serde_json::from_str(&response.body).map_err(|_| {
            self.accounts
                .refused("plex.tv said whose the token is unreadably")
        })?;
        Ok(Some(who.id.to_string()))
    }

    /// The identifier Plex says it is, which plex.tv files its shares under.
    pub(super) async fn machine(&self) -> Result<String, Failure> {
        let served: Served = self
            .read(IDENTITY, "Plex did not say which server it is")
            .await?;
        Ok(served.machine_identifier)
    }

    /// Each library of the server `machine`, as plex.tv lists it: the key Plex files it
    /// under, and the id plex.tv shares it by.
    pub(super) async fn libraries_at_plex_tv(
        &self,
        machine: &str,
    ) -> Result<Vec<(String, u64)>, Failure> {
        let response = self
            .as_owner(Method::Get, &format!("{SERVERS}/{machine}"), None)
            .await?;
        Ok(attributes(&response.body, SECTION, &["key", "id"])
            .into_iter()
            .filter_map(|read| match read.as_slice() {
                [Some(key), Some(id)] => Some((key.clone(), id.parse().ok()?)),
                _ => None,
            })
            .collect())
    }

    /// Share the libraries `libraries`, by plex.tv's ids, of the server `machine` with the
    /// plex.tv account `id`, held to `settings` from the moment it is made.
    pub(super) async fn share(
        &self,
        machine: &str,
        id: &str,
        libraries: &[u64],
        settings: serde_json::Value,
    ) -> Result<(), Failure> {
        let invited: u64 = id.parse().map_err(|_| {
            self.accounts
                .refused("plex.tv named the account unreadably")
        })?;
        let body = serde_json::json!({
            "server_id": machine,
            "shared_server": { "library_section_ids": libraries, "invited_id": invited },
            "sharing_settings": settings,
        });
        self.as_owner(
            Method::Post,
            &format!("{SERVERS}/{machine}/shared_servers"),
            Some(body.to_string()),
        )
        .await
        .map(drop)
    }

    /// Share every library Plex holds with the Home account `id`.
    async fn shared_with(&self, id: &str) -> Result<(), Failure> {
        let machine = self.machine().await?;
        let libraries: Vec<u64> = self
            .libraries_at_plex_tv(&machine)
            .await?
            .into_iter()
            .map(|(_, id)| id)
            .collect();
        self.share(&machine, id, &libraries, serde_json::json!({}))
            .await
    }

    /// Remove the Home account `id`.
    async fn removed(&self, id: &str) -> Result<(), Failure> {
        self.as_owner(Method::Delete, &format!("{HOME_USERS}/{id}"), None)
            .await
            .map(drop)
    }

    fn not_an_app(app: &str) -> Failure {
        Failure::Refused {
            service: super::SERVICE.to_owned(),
            detail: format!("{app:?} is not one lowercase word an app's account can be titled for"),
        }
    }
}

#[async_trait]
impl AppKeys for Plex {
    async fn filed_as(&self, app: &str) -> Result<Vec<String>, Failure> {
        let mut keys = Vec::new();
        for user in self.made_for(app).await? {
            keys.push(self.switched_to(&user.id).await?);
        }
        Ok(keys)
    }

    async fn dated(&self, app: &str) -> Result<Vec<Dated>, Failure> {
        Ok(self
            .made_for(app)
            .await?
            .iter()
            .map(|_| Dated {
                created: None,
                last_used: None,
            })
            .collect())
    }

    async fn mint(&self, app: &str) -> Result<String, Failure> {
        let title = titled(app).ok_or_else(|| Self::not_an_app(app))?;
        let kept = self.kept()?;
        let before = self.home().await?;
        let asked = form_encoded(&[("title", &title)]);
        self.as_owner(Method::Post, &format!("{HOME_USERS}?{asked}"), None)
            .await?;
        let made: Vec<HomeUser> = self
            .home()
            .await?
            .into_iter()
            .filter(|user| user.managed && user.title == title && !before.contains(user))
            .collect();
        let [made] = made.as_slice() else {
            return Err(self.accounts.refused(
                "plex.tv did not answer with exactly one new managed account for the app",
            ));
        };
        if let Err(why) = kept.made(app, &made.id) {
            let _ = self.removed(&made.id).await;
            return Err(self.unkept(&why));
        }
        let minted = async {
            self.shared_with(&made.id).await?;
            self.switched_to(&made.id).await
        }
        .await;
        if minted.is_err() && self.removed(&made.id).await.is_ok() {
            let _ = kept.gone(&made.id);
        }
        minted
    }

    async fn answers_to(&self, key: &str) -> Result<(), Failure> {
        if self.server_refuses(key).await? {
            return Err(self.endpoint.unauthorised());
        }
        Ok(())
    }

    async fn revoke(&self, key: &str) -> Result<(), Failure> {
        let owner = self.admin_token().await?;
        let kept = self.kept()?;
        let Some(id) = self.whose(key).await? else {
            return if self.server_refuses(key).await? {
                Ok(())
            } else {
                Err(self
                    .accounts
                    .refused("plex.tv refuses the key and Plex still takes it"))
            };
        };
        if self.whose(&owner).await?.as_deref() == Some(id.as_str()) {
            return Err(self
                .accounts
                .refused("the key is the claiming account's own, which no app's key is"));
        }
        let made = kept.read().map_err(|why| self.unkept(&why))?;
        let home = self.home().await?;
        let ours = home
            .iter()
            .any(|user| user.id == id && user.managed && user.title.starts_with(TITLED));
        if !ours || !made.holds(&id) {
            return Err(self
                .accounts
                .refused("the key is no managed account this adapter made for an app"));
        }
        self.removed(&id).await?;
        if self.whose(key).await?.is_some() || !self.server_refuses(key).await? {
            return Err(self
                .accounts
                .refused("the account was removed and the key is still taken"));
        }
        kept.gone(&id).map_err(|why| self.unkept(&why))
    }

    async fn account(&self, app: &str) -> Result<OutsideAccount, Failure> {
        let made = self.made_for(app).await?;
        let [user] = made.as_slice() else {
            return Err(self.accounts.refused(if made.is_empty() {
                "this adapter made no account for the app"
            } else {
                "this adapter holds more than one account made for the app"
            }));
        };
        if user.uuid.is_empty() {
            return Err(self
                .accounts
                .refused("plex.tv named the app's account with no uuid"));
        }
        Ok(OutsideAccount {
            id: user.id.clone(),
            uuid: user.uuid.clone(),
            username: user.username.clone(),
            title: user.title.clone(),
        })
    }

    async fn listed_as(&self) -> Result<OutsideServer, Failure> {
        let listed: Listed = self
            .read(ROOT, "Plex did not say the name it is listed under")
            .await?;
        if listed.friendly_name.is_empty() || listed.machine_identifier.is_empty() {
            return Err(self
                .endpoint
                .refused("Plex named itself with no name or no identifier"));
        }
        Ok(OutsideServer {
            name: listed.friendly_name,
            id: listed.machine_identifier,
        })
    }

    async fn astray(&self, app: &str) -> Result<Vec<Astray>, Failure> {
        Ok(self
            .not_made_for(app)
            .await?
            .into_iter()
            .map(|user| Astray {
                id: user.id,
                name: user.title,
                removed_in: REMOVED_IN.to_owned(),
            })
            .collect())
    }
}
