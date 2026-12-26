//! Lobbies and the lobby/* commands (SERVER-CONTRACT §3.8).

use std::collections::HashMap;
use std::fmt::Write as _;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail};
use serde_json::value::RawValue;
use serde_json::{json, Map, Value};

use super::{args_of, from_raw, same, text, to_raw, Out, PeerRef, Server, Transport, MODE_AUTO};
use crate::applog::trunc;
use crate::{code, link, logf, uid};

/// Ends the id of every lobby on our direct relay, so a guest's master can
/// tell the host's verdict (log_host_transport). The host's game asks
/// instance/get either way (patcher start_transport.rs) and start_answer picks
/// the transport. An SDR lobby id is "L" + lowercase hex only.
pub const DIRECT_LOBBY_MARK: &str = "D";

/// How many lobby transport packets pass between two summaries; the payloads
/// themselves are never logged, only counted.
const TRANSPORT_LOG_EVERY: i64 = 64;

/// One player inside a lobby. data is the JSON the client sent (MPLobby
/// encodes user data with haxe.Json.print); None = never sent.
pub(super) struct Member {
    pub id: String,
    pub name: String,
    pub data: Option<Value>,
    pub peer: PeerRef,
}

impl Member {
    /// Whether p speaks for this member. An id alone proves nothing: a guest
    /// names its own Session id in its hello, so it could name the owner's. A
    /// remote member is the link it joined over; the local game is whichever
    /// of its master sockets is talking, so any local session holds a local
    /// member, and no remote peer ever does.
    fn held_by(&self, p: &PeerRef) -> bool {
        same(&self.peer, p) || (!p.remote() && !self.peer.remote())
    }
}

pub(super) struct Lobby {
    pub id: String,
    pub owner: String,
    pub master_steam: String,
    pub host_id: String,
    pub data: Map<String, Value>, // values are JSON strings (encodeData)
    pub is_private: Option<bool>,
    pub max_players: Option<i64>,
    pub users: Vec<Member>,
    /// Decided once, at creation.
    pub transport: Transport,
}

impl Lobby {
    /// The id a member is known by inside this lobby: the id its own game
    /// calls itself (user/login "uid"), on either transport, as the vanilla
    /// master does. The game compares member ids with its own id and with the
    /// player ids in its saves (LoadMultiGame.isHostIn, LobbyState
    /// userCanJoin/getPlayer, MPLobby owner checks). On SDR the authenticated
    /// Steam id is used. "" means the peer never said who it is; such a peer
    /// cannot create or join a lobby.
    pub fn id_of(&self, p: &PeerRef) -> String {
        if self.transport == Transport::Sdr {
            let s = p.steam_id();
            if !s.is_empty() {
                return s;
            }
        }
        p.game_id()
    }

    /// The member p speaks for, if any.
    fn member_of(&self, p: &PeerRef) -> Option<usize> {
        let id = self.id_of(p);
        self.users.iter().position(|u| u.id == id && u.held_by(p))
    }

    /// Every member but those named except.
    fn recipients(&self, except: &str) -> Vec<PeerRef> {
        self.users
            .iter()
            .filter(|u| u.id != except)
            .map(|u| u.peer.clone())
            .collect()
    }

    /// The LobbyInfo the client parses (a copy, marshalled after the lock).
    pub fn info(&self) -> Value {
        let users: Vec<Value> = self
            .users
            .iter()
            .map(|u| json!({"id": u.id, "name": u.name, "data": u.data.clone().unwrap_or_else(|| json!(""))}))
            .collect();
        json!({
            "id": self.id,
            "owner": self.owner,
            "props": {"data": self.data, "isPrivate": self.is_private, "maxPlayers": self.max_players},
            "users": users,
        })
    }
}

#[derive(Default)]
pub(super) struct Lobbies {
    pub by_id: HashMap<String, Lobby>,
    // Retain authenticated slots across the switch to the reconnect lobby.
    sdr_slots: std::collections::HashSet<String>,
    manual: Option<String>,
    misses: Vec<(IpAddr, Instant, Box<str>)>,
    pub codes: HashMap<String, String>, // short code -> lobby id
    /// The latest locally created lobby; never a remote guest's lobby.
    pub invite_lobby: String,
    /// The transport of the latest game (not reconnect) lobby created
    /// locally; the in-game reconnect lobby reuses it (lobby_create).
    pub game_transport: Option<Transport>,
    /// What the game that started last really runs on (instance/get); None
    /// until a start, and again once the next game lobby is created.
    pub running: Option<Transport>,
    packets: i64, // lobby transport packets seen (lobby/chat fan-out)
    packet_bytes: i64,
}

impl Lobbies {
    // Under the lobby lock: parallel links share one rolling window. Refusals
    // never extend it, and existing members need no lookup to keep playing.
    pub(super) fn check_code(&mut self, from: Option<IpAddr>, now: Instant, short: &str) -> Out {
        // Never retain arbitrary request text in the window.
        if short.len() > code::COMBINED_LENGTH {
            return Ok(None);
        }
        let info = |l: &Self| l.by_id.get(l.codes.get(short)?).map(Lobby::info);
        let Some(ip) = from.map(|a| a.to_canonical()) else {
            return Ok(info(self));
        };
        self.misses
            .retain(|(_, at, _)| now.duration_since(*at) < Duration::from_secs(60));
        // A code tried too early may be valid now. Retrying a known miss
        // checks no new candidate and never extends its expiry.
        let mut count = 0;
        for (a, _, previous) in &self.misses {
            if *a == ip {
                if previous.as_ref() == short {
                    return Ok(info(self));
                }
                count += 1;
            }
        }
        if self.misses.len() >= 60 || count >= 10 {
            bail!("Too many wrong codes. Try again in a minute.");
        }
        let result = info(self);
        if result.is_none() {
            self.misses.push((ip, now, short.into()));
        }
        Ok(result)
    }
}

fn member_data(a: &Value, p: &PeerRef) -> anyhow::Result<Option<Value>> {
    let data = a.get("data");
    if p.remote() && data.is_some_and(|v| v.to_string().len() > 64 * 1024) {
        bail!("Lobby member data too large")
    }
    Ok(data.cloned())
}

fn push_all(to: &[PeerRef], cmd: &str, args: &Value) {
    let raw = to_raw(args);
    for p in to {
        p.push(cmd, &raw);
    }
}

/// An id whose first character is a valid UserID platform char ('L' =
/// Lobby); the client rejects anything else.
fn new_lobby_id(t: Transport) -> String {
    let mut b = [0u8; 8];
    crate::rand_bytes(&mut b);
    let mark = if t == Transport::Direct {
        DIRECT_LOBBY_MARK
    } else {
        ""
    };
    format!("L{}{mark}", crate::wsx::hex(&b))
}

/// Whether a lobby data value is the boolean true. Lobby data values are JSON
/// strings holding haxe-serialized values ("t" = true); a bare JSON true is
/// accepted too.
pub(super) fn haxe_true(v: &Value) -> bool {
    match v {
        Value::String(s) => s == "t",
        Value::Bool(b) => *b,
        _ => false,
    }
}

/// Whether a host's answer is a lobby, not the null that means "no such lobby".
pub(super) fn is_lobby_info(v: &Value) -> bool {
    v.get("id")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty())
}

impl Server {
    /// Publishes only the current local owner's lobby as the native Steam
    /// lobby. The setter queues desired state, so holding the store lock never
    /// waits for Steam or I/O.
    pub(super) fn sync_invite(&self, l: &mut Lobbies) {
        let Some(b) = &self.opt.bridge else { return };
        let mut invite = String::new();
        if let Some(lb) = l.by_id.get(&l.invite_lobby) {
            if let Some(u) = lb
                .users
                .iter()
                .find(|u| u.id == lb.owner && !u.peer.remote())
            {
                if let Some(id64) = uid::steam_id64(&u.peer.steam_id()) {
                    if let (account_id, true) = code::account_id(id64) {
                        invite = code::encode_steam(code::Steam {
                            flags: 0,
                            account_id,
                            key: self.opt.link_key,
                        });
                        l.codes.insert(invite.clone(), lb.id.clone());
                    }
                }
            }
        }
        b.set_lobby_invite(&invite);
    }

    /// Drops a player from the lobby it left, or from every lobby it was in
    /// when it disconnected (only is "").
    pub(super) fn peer_gone(&self, p: &PeerRef, only: &str) {
        if p.user_id().is_empty() {
            return;
        }
        // (lobby, the leaver as this lobby knew it, owner, remaining, recipients)
        let mut affected = Vec::new();
        {
            let mut l = self.lobbies();
            let mut emptied = Vec::new();
            for lb in l.by_id.values_mut() {
                if !only.is_empty() && lb.id != only {
                    continue;
                }
                let id = lb.id_of(p);
                let Some(i) = lb.users.iter().position(|u| u.id == id && same(&u.peer, p)) else {
                    continue;
                };
                lb.users.remove(i);
                if lb.users.is_empty() {
                    emptied.push(lb.id.clone());
                    continue;
                }
                if lb.owner == id {
                    lb.owner = lb.users[0].id.clone();
                }
                let to = lb.recipients(&id);
                affected.push((lb.id.clone(), id, lb.owner.clone(), lb.users.len(), to));
            }
            // A voluntary pre-game leave frees the seat for a change of route.
            // A lost link or the transition to a running game does not.
            if !only.is_empty() && p.over_sdr() && l.running.is_none() && !affected.is_empty() {
                l.sdr_slots.remove(&p.game_id());
            }
            for id in emptied {
                l.by_id.remove(&id);
                l.codes.retain(|_, lid| *lid != id);
            }
            self.sync_invite(&mut l);
        }
        for (lid, id, owner, remain, to) in affected {
            logf!(
                self.opt.log,
                "master: {id} left lobby {lid}, {remain} member(s) remain, owner {owner}"
            );
            push_all(&to, "lobby/leave", &json!({"id": lid, "uid": id}));
            if owner != id {
                push_all(&to, "lobby/transfer", &json!({"id": lid, "uid": owner}));
            }
        }
    }

    /// A guest forwards every lobby command to the host's master, which holds
    /// the authoritative state. Creating a lobby makes this player a host: the
    /// link to the last one goes, and with it the forwarding.
    pub(super) fn lobby_command(&self, cmd: &str, args: Option<&RawValue>, p: &PeerRef) -> Out {
        if !p.remote() && cmd == "lobby/create" {
            if let Some(cl) = self.uplink() {
                self.drop_link(&cl);
            }
        }
        if !p.remote() && !matches!(cmd, "lobby/resolveShortCode" | "lobby/infoInvite") {
            if let Some(cl) = self.uplink() {
                let r = cl
                    .call(cmd, args.map(ToOwned::to_owned))
                    .map(|r| from_raw(r.as_deref()));
                if let (Ok(v), "lobby/join") = (&r, cmd) {
                    self.log_host_transport(v);
                    self.state().joined = text(v, "id");
                }
                return r.map(Some);
            }
        }
        let a = args_of(args);
        match cmd {
            // Guests host on their own master.
            "lobby/create" if p.remote() => {
                bail!("Cannot create a lobby on another player's PC; restart the game")
            }
            "lobby/create" => {
                #[cfg(feature = "harness")]
                let ghost = self.harness_ghost(&a, p);
                let r = self.lobby_create(&a, p);
                #[cfg(feature = "harness")]
                if let Some(id) = ghost {
                    self.lobby_command("lobby/leave", Some(&to_raw(&json!({"id": id}))), p)?;
                }
                r
            }
            "lobby/join" => self.lobby_join(&a, p),
            "lobby/leave" => {
                // The game leaves an old lobby late, after it created the next.
                self.peer_gone(p, &text(&a, "id"));
                Ok(None)
            }
            "lobby/list" if p.remote() => Ok(Some(json!([]))),
            "lobby/list" => Ok(Some(self.lobby_list())),
            "lobby/info" if p.remote() => Ok(self
                .lobbies()
                .by_id
                .get(&text(&a, "id"))
                .filter(|lb| lb.member_of(p).is_some())
                .map(Lobby::info)),
            "lobby/info" => Ok(self.lobby_info(&text(&a, "id"))),
            "lobby/infoInvite" => self.lobby_info_invite(&a, p),
            "lobby/setData" => self.lobby_set_data(&a, p).map(|()| None),
            "lobby/setUserData" => self.lobby_set_user_data(&a, p).map(|()| None),
            "lobby/chat" => self.lobby_chat(&a, p).map(|()| None),
            "lobby/transfer" => self.lobby_transfer(&a, p).map(|()| None),
            "lobby/report" => Ok(None),
            "lobby/makeShortCode" if p.remote() => bail!("Only the host can issue a direct code"),
            "lobby/makeShortCode" => self.lobby_make_short_code(&a, p),
            "lobby/initInvite" => {
                let id = text(&a, "id");
                let short = self.issue_invite(&id, p)?;
                logf!(
                    self.opt.log,
                    "master: Steam invite for {id} carries the join code"
                );
                Ok(Some(json!(short)))
            }
            "lobby/resolveShortCode" => self.lobby_resolve_short_code(&a, args, p, cmd),
            _ => Err(anyhow!("Unknown command {cmd}")),
        }
    }

    /// The lobby a code or invitation names, as the host we are still linked to
    /// knows it. None: it is another host's, or this one does not answer; the
    /// code's own routes are next. same: the code leads to this very host over
    /// SDR. There is one stream per host, so another try would end the link and
    /// the game on it: its answer, however late, is final.
    fn ask_uplink(
        &self,
        cl: &Arc<link::Client>,
        cmd: &str,
        args: Option<Box<RawValue>>,
        same: bool,
    ) -> anyhow::Result<Option<Value>> {
        let wait = if same {
            super::route::SDR_CALL_TIMEOUT
        } else {
            super::route::UPLINK_PROBE_TIMEOUT
        };
        let e = match cl.call_within(cmd, args, wait) {
            Ok(r) => {
                let v = from_raw(r.as_deref());
                if is_lobby_info(&v) {
                    return Ok(Some(self.host_answer(Some(cl), v)));
                }
                anyhow!("the host does not know this join code")
            }
            Err(e) => e,
        };
        logf!(
            self.opt.log,
            "master: the current host failed {cmd}: {}",
            code::mask(&format!("{e:#}"))
        );
        if same && !cl.closed() {
            bail!("Cannot join over Steam: {e:#}. Try again");
        }
        Ok(None)
    }

    /// After a try of another host: the link that worked replaces the old one;
    /// when none did, the player stays with the old host.
    fn settle_uplink(&self, old: Arc<link::Client>) {
        let mut st = self.state();
        match &st.client {
            None if !old.closed() => st.client = Some(old),
            Some(cl) if !Arc::ptr_eq(cl, &old) => {
                drop(st);
                old.close();
            }
            _ => {}
        }
    }

    /// WARTALES_MP_TEST_LATE_LEAVE=1: every lobby/create of the game becomes
    /// create, create, leave of the first (issue #17); returns the first's id.
    #[cfg(feature = "harness")]
    fn harness_ghost(&self, a: &Value, p: &PeerRef) -> Option<Value> {
        if std::env::var("WARTALES_MP_TEST_LATE_LEAVE").as_deref() != Ok("1") {
            return None;
        }
        let id = self.lobby_create(a, p).ok()??;
        logf!(
            self.opt.log,
            "WMP_TEST_SEAM: lobby {id} is created twice; the first is left late"
        );
        Some(id)
    }

    /// The guest's view of the host's verdict, which travels in the lobby id
    /// the host's master minted (DIRECT_LOBBY_MARK); this only makes it visible.
    fn log_host_transport(&self, v: &Value) {
        let id = text(v, "id");
        if id.is_empty() {
            return;
        }
        let t = if id.ends_with(DIRECT_LOBBY_MARK) {
            Transport::Direct
        } else {
            Transport::Sdr
        };
        logf!(
            self.opt.log,
            "master: joined lobby {id}; the host's master chose {t} (owner id {})",
            text(v, "owner")
        );
    }

    /// Runs the transport choice for a new lobby with what is known right now.
    fn decide_transport(&self) -> anyhow::Result<(Transport, String)> {
        let sdr = self.opt.sdr_status.as_ref().map_or_default(|f| f());
        let punch = self.opt.punch.as_ref().is_some_and(|p| p.ready());
        // Without SDR and punch the endpoint alone decides whether to host at
        // all (choose_transport): only then is its refresh worth the wait.
        let decisive =
            matches!(&*self.opt.transport, MODE_AUTO | "") && sdr.known && !sdr.ok && !punch;
        let fresh = self.opt.fresh_endpoint.as_ref().filter(|_| decisive);
        let (ep, ep_err) = match fresh.or(self.opt.endpoint.as_ref()) {
            Some(f) => match f() {
                Ok(e) => (e, None),
                Err(e) => (crate::nat::Endpoint::default(), Some(format!("{e:#}"))),
            },
            None => (
                crate::nat::Endpoint::default(),
                Some("no endpoint resolver".into()),
            ),
        };
        super::transport::choose_transport(&self.opt.transport, &ep, ep_err.as_deref(), &sdr, punch)
    }

    /// Replies with the new lobby id only; the client builds the LobbyInfo
    /// itself. The transport is decided here, once per lobby.
    ///
    /// The in-game reconnect lobby (Game.createLobby, data isReconnect) is the
    /// drop-in door of a game already running on some transport: its member
    /// ids must be rendered the same way as the game's players were (Game.hx
    /// getServerID compares them with state.players[].user), so it reuses the
    /// transport of the host's game lobby instead of deciding afresh.
    pub(super) fn lobby_create(&self, a: &Value, p: &PeerRef) -> Out {
        let log = &self.opt.log;
        let props = a.get("props").filter(|v| v.is_object());
        let reconnect = props
            .and_then(|pr| pr.get("data"))
            .and_then(|d| d.get("isReconnect"))
            .is_some_and(haxe_true);
        let pinned = self.lobbies().game_transport;
        let (transport, reason) = match pinned {
            Some(t) if reconnect && !p.remote() => (
                t,
                "reconnect lobby keeps the running game's transport".to_string(),
            ),
            _ => self.decide_transport().map_err(|e| {
                logf!(
                    log,
                    "master: lobby creation by {} ({}) REFUSED: {e:#}",
                    p.name(),
                    p.user_id()
                );
                anyhow!("Cannot host: {e:#}")
            })?,
        };
        let mut lb = Lobby {
            host_id: String::new(),
            id: new_lobby_id(transport),
            owner: String::new(),
            master_steam: p.steam_id(),
            data: Map::new(),
            is_private: None,
            max_players: None,
            users: Vec::new(),
            transport,
        };
        lb.owner = lb.id_of(p);
        lb.host_id.clone_from(&lb.owner);
        if lb.owner.is_empty() {
            logf!(
                log,
                "master: lobby creation by {} ({}) REFUSED: the game reported no player id",
                p.name(),
                p.user_id()
            );
            bail!("Cannot host: the game reported no player id");
        }
        let mut my_data = None;
        if let Some(pr) = props {
            if let Some(Value::Object(d)) = pr.get("data") {
                lb.data.clone_from(d);
            }
            lb.is_private = pr.get("isPrivate").map(haxe_true);
            lb.max_players = pr.get("maxPlayers").and_then(Value::as_i64);
            my_data = pr.get("myData").cloned();
        }
        lb.users.push(super::lobby::Member {
            id: lb.owner.clone(),
            name: p.name(),
            data: my_data,
            peer: p.clone(),
        });
        let (id, owner) = (lb.id.clone(), lb.owner.clone());
        {
            let mut l = self.lobbies();
            l.by_id.insert(id.clone(), lb);
            if !p.remote() {
                if let Some(short) = l.manual.clone() {
                    l.codes.insert(short, id.clone());
                }
                l.invite_lobby.clone_from(&id);
                self.sync_invite(&mut l);
                if !reconnect {
                    l.sdr_slots.clear();
                    l.game_transport = Some(transport);
                    l.running = None;
                }
            }
        }
        logf!(
            log,
            "master: lobby {id} created by {} ({owner}), owner {owner}, props {}",
            p.name(),
            trunc(&props.map_or("null".into(), Value::to_string))
        );
        logf!(
            log,
            "master: lobby {id} game transport: {transport} ({reason})"
        );
        if transport == Transport::Sdr && p.steam_id().is_empty() {
            logf!(
                log,
                "master: WARNING: lobby {id} is on SDR but the host reported no Steam id; \
                 its game id {owner} is used and must be its Steam id for SDR to reach it"
            );
        }
        logf!(
            log,
            "master: lobby {id} lobby-phase transport is lobby/chat on this connection \
             (mpman LobbyService, no second socket)"
        );
        Ok(Some(json!(id)))
    }

    /// A guest that joins the same lobby a second time without having left is
    /// simply refreshed ("rejoined"). The game itself cannot survive that (the
    /// new Lobby's constructor leaves Lobby.inst first, and the HostWT.connect
    /// that follows throws "Lobby not found <id>"); it only happens when the
    /// first join hung and the player clicked Join again.
    pub(super) fn lobby_join(&self, a: &Value, p: &PeerRef) -> Out {
        let log = &self.opt.log;
        let lid = text(a, "id");
        let data = member_data(a, p)?;
        if let Some(why) = self.wrong_transport(p) {
            logf!(
                log,
                "master: {} ({}) cannot join lobby {lid}: the running game's transport is not theirs ({why})",
                p.name(),
                p.user_id()
            );
            bail!(super::modcheck::refusal(why).unwrap_or(why));
        }
        if p.game_id().is_empty() {
            bail!("Cannot join: missing player id; update wartales-mp");
        }
        let mut l = self.lobbies();
        let Lobbies {
            by_id, sdr_slots, ..
        } = &mut *l;
        let Some(lb) = by_id.get_mut(&lid) else {
            bail!("Unknown lobby {lid}")
        };
        let id = lb.id_of(p);
        // serve_sdr_link binds both ids to the transport's authenticated peer.
        if p.remote() && (id == lb.host_id || (sdr_slots.contains(&id) && !p.over_sdr())) {
            bail!("Already in lobby or reserved for a Steam invitation");
        }
        let mut replaced = None;
        if let Some(u) = lb.users.iter_mut().find(|u| u.id == id) {
            // A guest reconnecting over a new link takes its slot over; the
            // local game's slot is never taken by a remote peer, whatever id
            // that peer claims.
            if p.remote() && (!u.peer.remote() || (u.peer.over_sdr() && !p.over_sdr())) {
                bail!("Already in lobby");
            }
            u.data.clone_from(&data);
            replaced = Some(std::mem::replace(&mut u.peer, p.clone()));
            u.name = p.name();
        }
        let found = replaced.is_some();
        if !found {
            if lb
                .max_players
                .is_some_and(|m| i64::try_from(lb.users.len()).unwrap_or(i64::MAX) >= m)
            {
                bail!("Lobby is full");
            }
            lb.users.push(Member {
                id: id.clone(),
                name: p.name(),
                data: data.clone(),
                peer: p.clone(),
            });
        }
        if p.over_sdr() {
            sdr_slots.insert(id.clone());
        }
        let info = lb.info();
        let transport = lb.transport;
        let to = if found {
            Vec::new()
        } else {
            lb.recipients(&id)
        };
        drop(l);

        if transport == Transport::Sdr && p.steam_id().is_empty() {
            logf!(
                log,
                "master: WARNING: {} joined SDR lobby {lid} without a Steam id (as {id}); \
                 its game id is used and must be its Steam id for SDR to reach it",
                p.name()
            );
        }
        if let Some(old) = replaced {
            if !same(&old, p) && old.over_sdr() {
                old.retire_sdr();
            }
            logf!(log, "master: {} ({id}) rejoined lobby {lid}", p.name());
        } else {
            // MPLobby.onCommand@54985 runs haxe.Unserializer over args.data and
            // answers false - dropping the joiner - when it yields null, so the
            // push always carries something that unserializes: "z" is the haxe
            // encoding of Int 0.
            let data = data.unwrap_or_else(|| json!("z"));
            push_all(
                &to,
                "lobby/join",
                &json!({"id": lid, "uid": id, "name": p.name(), "data": data}),
            );
            logf!(
                log,
                "master: {} ({id}) joined lobby {lid} ({transport}), told {} peer(s)",
                p.name(),
                to.len()
            );
        }
        Ok(Some(info))
    }

    pub(super) fn lobby_list(&self) -> Value {
        let l = self.lobbies();
        Value::Array(
            l.by_id
                .values()
                .filter(|lb| lb.is_private != Some(true))
                .map(Lobby::info)
                .collect(),
        )
    }

    /// None (no args) is what the client treats as "not found".
    pub(super) fn lobby_info(&self, id: &str) -> Option<Value> {
        self.lobbies().by_id.get(id).map(Lobby::info)
    }

    pub(super) fn lobby_set_data(&self, a: &Value, p: &PeerRef) -> anyhow::Result<()> {
        let lid = text(a, "id");
        let mut l = self.lobbies();
        let Some(lb) = l.by_id.get_mut(&lid) else {
            bail!("Unknown lobby {lid}")
        };
        let data = match a.get("data") {
            Some(Value::Object(m)) => Some(m.clone()),
            Some(Value::Null) => None,
            _ => bail!("Invalid data"),
        };
        if lb.member_of(p).is_none_or(|i| lb.users[i].id != lb.owner) {
            bail!("Cannot set data if not owner");
        }
        if let Some(d) = &data {
            lb.data.extend(d.clone());
        }
        let to = lb.recipients(&lb.id_of(p));
        drop(l);
        push_all(
            &to,
            "lobby/setData",
            &json!({"id": lid, "data": data.map_or(Value::Null, Value::Object)}),
        );
        Ok(())
    }

    pub(super) fn lobby_set_user_data(&self, a: &Value, p: &PeerRef) -> anyhow::Result<()> {
        let lid = text(a, "id");
        let mut l = self.lobbies();
        let Some(lb) = l.by_id.get_mut(&lid) else {
            bail!("Unknown lobby {lid}")
        };
        let Some(i) = lb.member_of(p) else {
            bail!("Not in lobby {lid}")
        };
        let data = member_data(a, p)?;
        lb.users[i].data.clone_from(&data);
        let id = lb.users[i].id.clone();
        let to = lb.recipients(&lb.id_of(p));
        drop(l);
        push_all(
            &to,
            "lobby/setUserData",
            &json!({"id": lid, "uid": id, "data": data}),
        );
        Ok(())
    }

    /// lobby/chat is also the lobby transport: mpman's LobbyService has no
    /// socket of its own and tunnels every hxbit packet through lobby/chat as
    /// a haxe.Serializer string of LobbyMessageData.Packet(Bytes, targetUid)
    /// (SERVER-CONTRACT §7). The fan-out reaches every other member verbatim,
    /// which then filters on the target uid embedded in the payload
    /// (LobbyService.onMessage@54929): member ids are exactly the ids the
    /// games reported (id_of), as the vanilla server sent them.
    pub(super) fn lobby_chat(&self, a: &Value, p: &PeerRef) -> anyhow::Result<()> {
        let lid = text(a, "id");
        let mut l = self.lobbies();
        let Some(lb) = l.by_id.get(&lid) else {
            bail!("Unknown lobby {lid}")
        };
        let Some(i) = lb.member_of(p) else {
            bail!("Not in lobby {lid}")
        };
        let id = lb.users[i].id.clone();
        let to = lb.recipients(&id);
        let msg = a.get("msg").cloned().unwrap_or(Value::Null);
        let args = to_raw(&json!({"id": lid, "uid": id, "msg": msg}));
        let size = a.get("msg").map_or(0, |m| m.to_string().len());
        l.packets += 1;
        l.packet_bytes += i64::try_from(size).unwrap_or(i64::MAX);
        let (n, total) = (l.packets, l.packet_bytes);
        drop(l);
        for t in &to {
            t.push("lobby/chat", &args);
        }
        if n == 1 || n % TRANSPORT_LOG_EVERY == 0 {
            logf!(
                self.opt.log,
                "master: lobby transport {lid}: packet #{n} from {id}, {size} B to {} peer(s), {total} B total",
                to.len()
            );
        }
        Ok(())
    }

    /// The new owner comes from the client, so it is only ever accepted when it
    /// names a member of this lobby: member ids are rendered by us (id_of).
    pub(super) fn lobby_transfer(&self, a: &Value, p: &PeerRef) -> anyhow::Result<()> {
        let (lid, to_uid) = (text(a, "id"), text(a, "uid"));
        let mut l = self.lobbies();
        let Some(lb) = l.by_id.get_mut(&lid) else {
            bail!("Unknown lobby {lid}")
        };
        if lb.member_of(p).is_none_or(|i| lb.users[i].id != lb.owner) {
            bail!("Cannot transfer if not owner");
        }
        if !lb.users.iter().any(|u| u.id == to_uid) {
            bail!("Unknown user {to_uid}");
        }
        lb.owner.clone_from(&to_uid);
        let to = lb.recipients(&lb.id_of(p));
        self.sync_invite(&mut l);
        drop(l);
        push_all(&to, "lobby/transfer", &json!({"id": lid, "uid": to_uid}));
        Ok(())
    }

    /// Issues a direct-only manual code. Steam invitations carry their own
    /// routes independently. The WAN address can change between lobbies, so an
    /// endpoint that STUN does not confirm just now is not trusted from the cache.
    fn lobby_make_short_code(&self, a: &Value, p: &PeerRef) -> Out {
        let lid = text(a, "id");
        self.lobbies()
            .by_id
            .get(&lid)
            .filter(|lb| lb.member_of(p).is_some())
            .ok_or_else(|| anyhow!("Unknown lobby {lid}"))?;
        #[cfg(feature = "harness")]
        if let Some(short) = crate::sdrbridge::harness::host_code(self.opt.link_key) {
            self.lobbies().codes.insert(short.clone(), lid);
            return Ok(Some(json!({"shortCode": short})));
        }
        let mut ep = self.endpoint_route_with_reachability(self.opt.endpoint.as_ref());
        let mut punch = self.punch_code(ep.as_ref().ok().copied());
        // An error comes from a resolve that failed just now: not again.
        if let (None, Some(f), Ok(_)) = (&punch, &self.opt.fresh_endpoint, &ep) {
            let now = self.endpoint_route_with_reachability(Some(f));
            if now.as_ref().ok() != ep.as_ref().ok() {
                punch = self.punch_code(now.as_ref().ok().copied());
                ep = now;
            }
        }
        let short = match punch {
            Some(s) => s,
            None => match &ep {
                Err(e) => bail!("Cannot create direct join code: {e:#}; use a Steam invitation"),
                Ok((e, _)) => code::encode_direct(*e)?,
            },
        };
        let short = code::protect_direct(&short, self.code_tag)?;
        {
            let mut l = self.lobbies();
            l.manual = Some(short.clone());
            l.codes.insert(short.clone(), lid.clone());
        }
        match code::decode_any(&short) {
            Ok(code::Code {
                endpoint: Some(e),
                punch: Some(u),
                ..
            }) => logf!(
                self.opt.log,
                "master: manual join code for {lid} issued (direct {}, punch {})",
                e.addr(),
                u.addr()
            ),
            _ => logf!(
                self.opt.log,
                "master: manual join code for {lid} issued (direct {})",
                ep.as_ref()
                    .map_or("?".into(), |(e, _)| e.addr().to_string())
            ),
        }
        Ok(Some(json!({"shortCode": short})))
    }

    /// The Steam "invite friends" path. The game asks for it once per lobby,
    /// before it creates a friends-only Steam lobby, and writes the string we
    /// answer into that lobby's "invite" data. A friend who clicks "Join Game"
    /// hands the same string to their own helper as lobby/infoInvite, so it
    /// must reach the original master even after ownership transfers.
    fn issue_invite(&self, lid: &str, p: &PeerRef) -> anyhow::Result<String> {
        let log = &self.opt.log;
        let (transport, steam) = {
            let l = self.lobbies();
            let Some(lb) = l.by_id.get(lid) else {
                bail!("Unknown lobby {lid}")
            };
            if lb.member_of(p).is_none() {
                bail!("Not in lobby")
            }
            (lb.transport, lb.master_steam.clone())
        };
        let ep = self.confirmed_route();
        let (st, sdr_why) = self.steam_route(&steam);
        let short = match (&ep, st) {
            (Ok(e), Some(s)) => code::encode_combined(*e, s)?,
            (Err(_), Some(s)) => code::encode_steam(s),
            (Ok(e), None) => {
                // No SDR route. A pending bridge, when only SDR reaches us from
                // the internet (the endpoint is unverified), is a "not yet",
                // not a code that could not work.
                let (verified, _) = self.endpoint_verified();
                if transport == Transport::Sdr || !verified {
                    if let Some(b) = &self.opt.bridge {
                        let (ready, why) = b.ready();
                        if !ready && !b.status().known {
                            logf!(log, "master: join code for {lid} not issued yet: {why}");
                            bail!("Steam relay not ready yet ({why}); ask for the code again in a few seconds");
                        }
                    }
                }
                code::protect_direct(&code::encode_endpoint(*e)?, self.code_tag)?
            }
            (Err(ep_err), None) => {
                logf!(
                    log,
                    "master: join code for {lid} cannot be issued: endpoint: {ep_err:#}; SDR: {sdr_why}"
                );
                if self.opt.bridge.as_ref().is_some_and(|b| !b.status().known) {
                    bail!("Steam relay not ready yet ({sdr_why}); ask for the code again in a few seconds");
                }
                bail!("No route to offer: {ep_err:#}; {sdr_why}");
            }
        };
        self.lobbies().codes.insert(short.clone(), lid.into());
        let mut routes = String::new();
        if let Ok(e) = &ep {
            routes = format!("direct {}", e.addr());
            if !self.endpoint_verified().0 {
                routes += " (unverified)";
            }
        }
        match st {
            Some(s) => {
                if !routes.is_empty() {
                    routes += ", then ";
                }
                let _ = write!(routes, "SDR to SteamID {}", s.steam_id64());
            }
            None => {
                let _ = write!(routes, "; no SDR route: {sdr_why}");
            }
        }
        logf!(log, "master: join code for {lid} issued (routes: {routes})");
        Ok(short)
    }

    fn remote_code(&self, short: &str, p: &PeerRef) -> Out {
        let code = code::normalize(short);
        let from = p.code_source().map(|a| {
            self.opt
                .punch
                .as_ref()
                .filter(|_| a.ip().is_loopback())
                .and_then(|ps| ps.udp_peer(a))
                .unwrap_or_else(|| a.ip())
        });
        let info = self.lobbies().check_code(from, Instant::now(), &code)?;
        Ok(self.for_guest(info, p))
    }

    /// Serves a Steam "Join Game": the value is what lobby/initInvite answered
    /// on the host, so it resolves like a typed join code and the game's
    /// lobby/join that follows is forwarded to the host as usual. A bare lobby
    /// id, which is what the vanilla master used, still works locally.
    pub(super) fn lobby_info_invite(&self, a: &Value, p: &PeerRef) -> Out {
        let invite = text(a, "invite");
        if p.remote() {
            return self.remote_code(&invite, p);
        }
        if let Some(info) = self.lobby_info(&invite) {
            return Ok(Some(info));
        }
        let resolve = json!({"shortCode": invite, "filters": {}});
        let raw = to_raw(&resolve);
        self.lobby_resolve_short_code(&resolve, Some(&raw), p, "lobby/infoInvite")
    }

    /// Where a guest becomes a guest: it decodes the code, opens the
    /// proxy-link to that host and asks the host's master for the lobby. cmd is
    /// what the game sent.
    pub(super) fn lobby_resolve_short_code(
        &self,
        a: &Value,
        args: Option<&RawValue>,
        p: &PeerRef,
        cmd: &str,
    ) -> Out {
        let short = text(a, "shortCode");
        if p.remote() {
            return self.remote_code(&short, p);
        }
        let mapped = self.lobbies().codes.get(&code::normalize(&short)).cloned();
        // Our own code (host pasting its own code) resolves locally.
        if let Some(id) = mapped {
            return Ok(self.lobby_info(&id));
        }
        let c = code::decode_any(&short);
        // A guest's reply code: the host punches back toward it.
        if let Ok(code::Code { reply: Some(r), .. }) = c {
            return Err(self.punch_reply(r));
        }
        if matches!(
            c,
            Ok(code::Code {
                endpoint: Some(_),
                steam: None,
                ..
            })
        ) && code::manual_bytes(code::normalize(&short).as_bytes()).is_none()
        {
            bail!(link::UPDATE);
        }
        // Reuse a link only if this code offers its route. A Steam-only
        // invitation after a direct join must really switch back to SDR.
        let old = self.uplink();
        if let Some(cl) = old.as_ref().filter(|cl| match c {
            Ok(code) if cl.sdr_host().is_some() => code.steam.is_some(),
            Ok(code) => code.endpoint.is_some(),
            Err(_) => true, // a bare lobby id
        }) {
            let ask = if cmd == "lobby/infoInvite" {
                Some(to_raw(&json!({"invite": short}))) // may be a bare lobby id
            } else {
                super::route::normalize_resolve_args(args)
            };
            let host = c.as_ref().ok().and_then(|c| c.steam);
            let same = host.is_some_and(|s| cl.sdr_host() == Some(s.steam_id64()));
            if let Some(v) = self.ask_uplink(cl, cmd, ask, same)? {
                return Ok(Some(v));
            }
        }
        let c = c.map_err(|_| anyhow!(link::UPDATE))?;
        let r = self.cascade(&c, args, p);
        if let Some(old) = old {
            self.settle_uplink(old);
        }
        r.map(Some)
    }
}
