//! Tokens: Biscuits rooted at a machine. Biscuit signs only with a key in
//! memory, and a machine's signing key may be one that never leaves a
//! secure element, so each service start makes a fresh [`TokenRoot`] and
//! has the machine's [`Signer`] sign its [`RootCertificate`]: this root
//! speaks for this machine from `from` to `until`. Certificates are public,
//! so they're kept and travel, and tokens outlive restarts; the root's
//! private half never touches a disk.
//!
//! One kind of token, for every actor, a bot or a cloud assistant: its
//! grant. It holds the actor's slug, its machine, the network it may act
//! in (its hosts) and one `right(...)` per action, reads (`right("read")`)
//! and acts alike, and it expires. Which sessions and identities it may
//! use are rows the receiver keeps by the token's revocation id. Attenuation
//! appends checks (a door, an earlier end, fewer actions, a page cursor),
//! which in Biscuit can only narrow. Verifying refuses a root the ground doesn't hold, one
//! out of its time, one whose machine's key didn't sign it, a revoked
//! token, and any authority block that isn't exactly what's minted here, so
//! no root can slip a rule or a fact of the ground's into a decision.
//!
//! **Schemas.** What "exactly what's minted" means is a [`Schema`]: the
//! rights a kind of grant may hold and the optional facts it may carry.
//! XenoNet's actor grants are [`Schema::XENONET`]; Xenolith's own grants,
//! for its clients, are [`Schema::XENOLITH`] (the ctx rights alone), under
//! its own root, with the same parser, roots and revocations. Two optional
//! facts, each at most once and only where the schema has room:
//!
//! - `key(id)`: the actor speaks with this context key (a Xenolith's
//!   `xns1_…`), so a peer can bind what that key signs to the grant's
//!   machine. It's honoured only over that machine's own connection
//!   ([`Token::key_over`]): the key and the grant are files on the machine,
//!   and a copy used from another machine binds nothing.
//! - `forward(alpn)`: the actor receives the machine's incoming
//!   connections on that ALPN (the forwardable ones are the composition
//!   root's to register; parsing only checks its form).
//!
//! Both are part of what the person approves when the grant is issued:
//! [`Binding::scopes`] folds them into the scopes hash the presence block
//! names.

use crate::vocab::{Act, Action, ActorSlug, MachineId, NetworkId, ReadScope, Request};
use crate::{AuthzError, Door, Ground, R};
use biscuit_auth::builder::{date, fact, int, string, Algorithm, Term};
use biscuit_auth::error::{FailedCheck, Format, Logic, Token as BiscuitError};
use biscuit_auth::limits::BinaryOpKind;
use biscuit_auth::{AuthorizerBuilder, AuthorizerLimits, Biscuit, BlockBuilder, DeserializationLimits, PrivateKey, PublicKey, UnverifiedBiscuit};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use xenonet_id::codec::{b64, hex, sha256, unb64};
use xenonet_id::sign::{Purpose, Signer, VerifyingKey};

/// The prefix of an actor's token.
pub const ACTOR_PREFIX: &str = "xenonet_actor_";
/// The prefix of an actor's token narrowed to the gateway.
pub const GATEWAY_PREFIX: &str = "xenonet_gateway_";
/// How long a page cursor lasts.
pub const CURSOR_MS: i64 = 5 * 60_000;

/// The longest token text read.
const TEXT_MAX: usize = 16 * 1024;
/// The longest place a page cursor holds.
const PAGE_MAX: usize = 1024;

// What an authority block may hold: these facts (the last two where the
// schema has room for them), and this one check.
const FACTS: [&str; 7] = ["actor", "machine", "network", "right", "expires", "key", "forward"];
const EXPIRY: &str = "check if time($time), expires($until), $time <= $until";

// Datalog that a token can't make slow: a decision is on a hot path. The
// step cap bounds the work, the same on every machine (each fact tried
// against a rule is a step, and each operation of an expression): a grant
// with every right, narrowed as often as its text can hold, stays far below
// it. It counts steps, not what one costs, so `takes` leaves out the ones
// that cost much. The time cap is wall-clock, so on a loaded machine a small
// one refused tokens it should allow; it stays as a backstop well above what
// a real decision takes.
fn limits() -> AuthorizerLimits {
    AuthorizerLimits { max_facts: 1000, max_iterations: 100, max_time: Duration::from_secs(2), max_steps: 50_000 }
}

// What a block a holder appends may compute: comparisons, sums and what a
// text holds, more than any narrowing of XenoNet's asks for. No regular
// expression: one is compiled again at each step that tries it, so a short
// block could hold a decision for many seconds under every cap (the clock is
// looked at only between passes). Nor closures, which nothing here needs.
fn takes() -> DeserializationLimits {
    use BinaryOpKind::{
        Add, And, Contains, Div, Equal, GreaterOrEqual, GreaterThan, HeterogeneousEqual, HeterogeneousNotEqual, LessOrEqual, LessThan, Mul, NotEqual, Or, Prefix, Sub, Suffix,
    };
    let mut l = DeserializationLimits::allow_everything();
    l.attenuations.allow_closures = false;
    l.attenuations.allowed_binary_ops = Some(HashSet::from([
        LessThan,
        LessOrEqual,
        GreaterThan,
        GreaterOrEqual,
        Equal,
        NotEqual,
        HeterogeneousEqual,
        HeterogeneousNotEqual,
        And,
        Or,
        Add,
        Sub,
        Mul,
        Div,
        Contains,
        Prefix,
        Suffix,
    ]));
    l
}

fn refused(message: impl Into<String>) -> AuthzError {
    AuthzError::new("token", message)
}

fn biscuit_error(e: BiscuitError) -> AuthzError {
    AuthzError::new("internal", format!("the token couldn't be made: {e}"))
}

// Biscuit's dates are whole seconds; times before 1970 are 1970.
fn to_date(ms: i64) -> Term {
    date(&(UNIX_EPOCH + Duration::from_secs((ms.max(0) / 1000) as u64)))
}

fn from_date(t: SystemTime) -> i64 {
    t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

/// A machine's word that a token root speaks for it, for a while.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootCertificate {
    machine: MachineId,
    root: VerifyingKey,
    from: i64,
    until: i64,
    sig: Vec<u8>,
}

impl RootCertificate {
    fn message(machine: &MachineId, root: &VerifyingKey, from: i64, until: i64) -> Vec<u8> {
        format!("{machine}\n{}\n{}\n{from}\n{until}", root.id(), b64(root.bytes())).into_bytes()
    }

    pub fn machine(&self) -> &MachineId {
        &self.machine
    }

    pub fn root(&self) -> &VerifyingKey {
        &self.root
    }

    pub fn from(&self) -> i64 {
        self.from
    }

    pub fn until(&self) -> i64 {
        self.until
    }

    /// The hint a token carries for its root: the first four bytes of the
    /// SHA-256 of the root key.
    pub fn key_id(&self) -> u32 {
        let h = sha256(self.root.bytes());
        u32::from_be_bytes([h[0], h[1], h[2], h[3]])
    }

    /// Whether `machine_key` signed it and `at` is within its time.
    pub fn verify(&self, machine_key: &VerifyingKey, at: i64) -> R<()> {
        if !machine_key.verify(Purpose::TOKEN_ROOT, &RootCertificate::message(&self.machine, &self.root, self.from, self.until), &self.sig) {
            return Err(AuthzError::new("root", format!("that token root isn't certified by {}'s signing key", self.machine)));
        }
        if at < self.from || at > self.until {
            return Err(AuthzError::new("root", format!("that token root of {} is out of its time", self.machine)));
        }
        Ok(())
    }

    fn biscuit_key(&self) -> R<PublicKey> {
        match &self.root {
            VerifyingKey::Ed25519(k) => PublicKey::from_bytes(k, Algorithm::Ed25519).map_err(|_| AuthzError::new("root", "that token root isn't a key")),
            VerifyingKey::P256(_) => Err(AuthzError::new("root", "a token root is an Ed25519 key")),
        }
    }

    pub fn to_json(&self) -> Value {
        json!({ "v": 1, "machine": self.machine.as_str(), "root": self.root.to_json(), "from": self.from, "until": self.until, "sig": b64(&self.sig) })
    }

    /// One read from its JSON; its signature isn't checked here.
    pub fn parse(v: &Value) -> Option<RootCertificate> {
        if v.get("v")?.as_i64()? != 1 {
            return None;
        }
        Some(RootCertificate {
            machine: MachineId::new(v.get("machine")?.as_str()?).ok()?,
            root: VerifyingKey::parse(v.get("root")?)?,
            from: v.get("from")?.as_i64()?,
            until: v.get("until")?.as_i64()?,
            sig: unb64(v.get("sig")?.as_str()?).filter(|s| (64..=72).contains(&s.len()))?,
        })
    }
}

/// A kind of grant: the rights its tokens may hold, and whether they may
/// carry `key(id)` and `forward(alpn)`. Parsing refuses a right or a fact
/// outside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Schema {
    pub rights: &'static [Action],
    pub key: bool,
    pub forward: bool,
}

impl Schema {
    /// XenoNet's actor grants: every right, the ctx rights an actor uses a
    /// shared space with among them, and both optional facts.
    pub const XENONET: Schema = Schema { rights: &Action::ALL, key: true, forward: true };
    /// Xenolith's grants for its clients, under its own root: the ctx
    /// rights alone, and a context key; no forward.
    pub const XENOLITH: Schema = Schema { rights: &[Action::CtxRead, Action::CtxAppend, Action::CtxWrite, Action::CtxAdmin], key: true, forward: false };

    pub fn allows(&self, right: Action) -> bool {
        self.rights.contains(&right)
    }
}

/// Whether `alpn` is an ALPN as a grant may name one: 1 to 64 lowercase
/// letters, digits and `.`, `/`, `_`, `-` (`xenolith/sync/2`).
pub fn is_alpn(alpn: &str) -> bool {
    (1..=64).contains(&alpn.len()) && alpn.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"./_-".contains(&b))
}

// A signing key's id: `xns1_` and 32 base32 characters.
fn is_signing_key_id(id: &str) -> bool {
    id.strip_prefix("xns1_").is_some_and(|k| k.len() == 32 && k.bytes().all(|b| b.is_ascii_lowercase() || (b'2'..=b'7').contains(&b)))
}

/// The optional facts of a grant: the context key it speaks with and the
/// ALPN it receives.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Binding {
    pub key: Option<String>,
    pub forward: Option<String>,
}

impl Binding {
    pub fn new(key: Option<&str>, forward: Option<&str>) -> R<Binding> {
        if key.is_some_and(|k| !is_signing_key_id(k)) {
            return Err(AuthzError::new("token", "a grant's key is a signing key's id, xns1_…"));
        }
        if forward.is_some_and(|a| !is_alpn(a)) {
            return Err(AuthzError::new("token", "a grant's forward names an ALPN"));
        }
        Ok(Binding { key: key.map(str::to_string), forward: forward.map(str::to_string) })
    }

    /// The scopes hash a grant's presence names (`Act::RegisterActor`'s
    /// `scopes`), with these facts in it: `rows` is the hash of the rows
    /// the receiver keeps. So a presence for a grant without a key or a
    /// forward can't be put on one with them.
    pub fn scopes(&self, rows: &[u8; 32]) -> [u8; 32] {
        let mut b = b"xenonet-authz-binding/1\n".to_vec();
        b.extend_from_slice(rows);
        for f in [&self.key, &self.forward] {
            let v = f.as_deref().unwrap_or("");
            b.extend_from_slice(format!("{}:{v}", v.len()).as_bytes());
        }
        sha256(&b)
    }
}

/// The key a machine mints tokens with, made fresh in memory at each start.
pub struct TokenRoot {
    pair: PrivateKey,
    cert: RootCertificate,
}

impl fmt::Debug for TokenRoot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[the token root {} of {}]", self.cert.root.id(), self.cert.machine)
    }
}

/// What an actor's token allows: its rights, where, and until when.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActorGrant {
    pub actor: ActorSlug,
    /// The one network it may act in, or any this machine is in.
    pub network: Option<NetworkId>,
    pub rights: Vec<Action>,
    /// Milliseconds since 1970.
    pub until: i64,
}

impl TokenRoot {
    /// A new root for `machine`, certified by `signer`, the machine's
    /// signing key, from `from` to `until`.
    pub fn new(machine: MachineId, signer: &dyn Signer, from: i64, until: i64) -> R<TokenRoot> {
        let pair = PrivateKey::new();
        let bytes: [u8; 32] = pair.public().to_bytes().try_into().map_err(|_| AuthzError::new("internal", "a token root isn't an Ed25519 key"))?;
        let root = VerifyingKey::Ed25519(bytes);
        let sig = signer.sign(Purpose::TOKEN_ROOT, &RootCertificate::message(&machine, &root, from, until))?;
        Ok(TokenRoot { pair, cert: RootCertificate { machine, root, from, until, sig } })
    }

    pub fn certificate(&self) -> &RootCertificate {
        &self.cert
    }

    fn mint(&self, bearer: Bearer, network: Option<NetworkId>, rights: Vec<Action>, until: i64, schema: &Schema, binding: Binding) -> R<Token> {
        if until > self.cert.until {
            return Err(AuthzError::new("token", "a token can't outlive its root"));
        }
        if let Some(r) = rights.iter().find(|r| !schema.allows(**r)) {
            return Err(AuthzError::new("token", format!("{} isn't a right this kind of grant holds", r.as_str())));
        }
        if (binding.key.is_some() && !schema.key) || (binding.forward.is_some() && !schema.forward) {
            return Err(AuthzError::new("token", "this kind of grant carries no such fact"));
        }
        let b = || -> Result<Biscuit, BiscuitError> {
            let mut b = Biscuit::builder().root_key_id(self.cert.key_id());
            b = b.fact(fact("actor", &[string(bearer.slug.as_str())]))?.fact(fact("machine", &[string(bearer.machine.as_str())]))?;
            if let Some(n) = &network {
                b = b.fact(fact("network", &[string(n.as_str())]))?;
            }
            for r in &rights {
                b = b.fact(fact("right", &[string(r.as_str())]))?;
            }
            if let Some(k) = &binding.key {
                b = b.fact(fact("key", &[string(k)]))?;
            }
            if let Some(a) = &binding.forward {
                b = b.fact(fact("forward", &[string(a)]))?;
            }
            b.fact(fact("expires", &[to_date(until)]))?.check(EXPIRY)?.build(&self.pair)
        };
        let biscuit = b().map_err(biscuit_error)?;
        Ok(Token { biscuit, root: self.cert.clone(), bearer, network, rights, until, key: binding.key, forward: binding.forward })
    }

    /// An actor's token, with one right per action it may do.
    pub fn mint_actor(&self, grant: &ActorGrant) -> R<Token> {
        self.mint_actor_with(grant, &Schema::XENONET, &Binding::default())
    }

    /// A grant of `schema`'s kind, with the optional facts `binding` holds.
    pub fn mint_actor_with(&self, grant: &ActorGrant, schema: &Schema, binding: &Binding) -> R<Token> {
        let mut rights = grant.rights.clone();
        rights.sort();
        rights.dedup();
        self.mint(Bearer { slug: grant.actor.clone(), machine: self.cert.machine.clone() }, grant.network.clone(), rights, grant.until, schema, binding.clone())
    }
}

/// Whom a token speaks for: an actor of a machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bearer {
    pub slug: ActorSlug,
    pub machine: MachineId,
}

/// One way to narrow a token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Narrowing {
    /// Only through this door (a gateway token: `Door(Door::Gateway)`).
    Door(Door),
    /// Only until then, in milliseconds since 1970.
    Until(i64),
    /// Only these actions.
    Actions(Vec<Action>),
    /// A page cursor: only this read, with these filters (their hash),
    /// until then. `after` is where the last page ended, base64url, which
    /// the cursor holds as data: it narrows nothing.
    Cursor { scope: ReadScope, filters: [u8; 32], until: i64, after: Option<String> },
}

/// A token, verified: minted here, or parsed against the ground's
/// certified roots. Logged, it names whom it's for and never its bytes.
pub struct Token {
    biscuit: Biscuit,
    root: RootCertificate,
    bearer: Bearer,
    network: Option<NetworkId>,
    rights: Vec<Action>,
    until: i64,
    key: Option<String>,
    forward: Option<String>,
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[the token of the actor {} on {}]", self.bearer.slug, self.bearer.machine)
    }
}

// The values of one fact in a token's authority block. A query trusts
// every block unless told otherwise, so this one names the authority: a
// holder's block can't add a right, a network or a later end here.
fn values<T>(a: &mut biscuit_auth::Authorizer, name: &str) -> R<Vec<T>>
where
    T: TryFrom<Term, Error = BiscuitError>,
{
    let rows: Vec<(T,)> = a.query_all(format!("data($x) <- {name}($x) trusting authority").as_str()).map_err(|e| refused(format!("that token couldn't be read: {e}")))?;
    Ok(rows.into_iter().map(|(v,)| v).collect())
}

fn one<T>(mut v: Vec<T>, name: &str) -> R<T> {
    match (v.pop(), v.is_empty()) {
        (Some(x), true) => Ok(x),
        _ => Err(refused(format!("that token doesn't name exactly one {name}"))),
    }
}

impl Token {
    pub fn bearer(&self) -> &Bearer {
        &self.bearer
    }

    pub fn network(&self) -> Option<&NetworkId> {
        self.network.as_ref()
    }

    pub fn rights(&self) -> &[Action] {
        &self.rights
    }

    /// When its authority ends; a narrowing may end it sooner.
    pub fn until(&self) -> i64 {
        self.until
    }

    pub fn root(&self) -> &RootCertificate {
        &self.root
    }

    /// The context key the grant names, whatever connection it came over:
    /// for showing it. To bind what the key signs, use `key_over`.
    pub fn key(&self) -> Option<&str> {
        self.key.as_deref()
    }

    /// The context key the grant names, when the token came over
    /// `connection`, the machine whose connection carried it (from the
    /// transport, never the sender's word), and that's the machine the
    /// grant is for. Over any other machine's connection it binds nothing.
    pub fn key_over(&self, connection: &MachineId) -> Option<&str> {
        (connection == &self.bearer.machine).then_some(self.key.as_deref()).flatten()
    }

    /// The ALPN the grant receives the machine's connections on.
    pub fn forward(&self) -> Option<&str> {
        self.forward.as_deref()
    }

    /// Its Biscuit revocation ids, one per block: revoking the first takes
    /// back the token and everything narrowed from it.
    pub fn revocation_ids(&self) -> Vec<Vec<u8>> {
        self.biscuit.revocation_identifiers()
    }

    /// Its first revocation id, in hex: what the receiver keeps of a token
    /// it minted, and revokes it by.
    pub fn id(&self) -> String {
        self.biscuit.revocation_identifiers().first().map(|id| hex(id)).unwrap_or_default()
    }

    /// The revocation ids of a token's text, in hex, without verifying it:
    /// only to look up what this machine already holds of them (why it was
    /// revoked, whether it issued it), never to allow anything.
    pub fn ids_of(text: &str, prefix: &str) -> Option<Vec<String>> {
        let body = text.strip_prefix(prefix).filter(|b| b.len() <= TEXT_MAX)?;
        let bytes = unb64(body)?;
        let unverified = UnverifiedBiscuit::from(&bytes).ok()?;
        Some(unverified.revocation_identifiers().iter().map(|id| hex(id)).collect())
    }

    /// The text to hand over: `prefix` and the base64url of the token.
    pub fn encode(&self, prefix: &str) -> R<String> {
        check_prefix(prefix)?;
        let bytes = self.biscuit.to_vec().map_err(biscuit_error)?;
        Ok(format!("{prefix}{}", b64(&bytes)))
    }

    /// A narrower token: this one with `narrowing` appended.
    pub fn attenuate(&self, narrowing: &Narrowing) -> R<Token> {
        let until_check =
            |b: BlockBuilder, until: i64| b.code_with_params("check if time($time), $time <= {until}", HashMap::from([("until".to_string(), to_date(until))]), HashMap::new());
        let block = || -> Result<BlockBuilder, BiscuitError> {
            let b = BlockBuilder::new();
            match narrowing {
                Narrowing::Door(d) => b.check(format!("check if door(\"{}\")", d.as_str()).as_str()),
                Narrowing::Until(t) => until_check(b, *t),
                Narrowing::Actions(list) if list.is_empty() => b.check("check if false"),
                Narrowing::Actions(list) => {
                    let any: Vec<String> = list.iter().map(|a| format!("action(\"{}\")", a.as_str())).collect();
                    b.check(format!("check if {}", any.join(" or ")).as_str())
                }
                Narrowing::Cursor { scope, filters, until, after } => {
                    let b = until_check(b.check(format!("check if op(\"{}\"), filters(\"{}\")", scope.as_str(), hex(filters)).as_str())?, *until)?;
                    b.fact(fact("page", &[string(after.as_deref().unwrap_or("")), int(*until)]))
                }
            }
        };
        let biscuit = self.biscuit.append(block().map_err(biscuit_error)?).map_err(biscuit_error)?;
        Ok(Token {
            biscuit,
            root: self.root.clone(),
            bearer: self.bearer.clone(),
            network: self.network.clone(),
            rights: self.rights.clone(),
            until: self.until,
            key: self.key.clone(),
            forward: self.forward.clone(),
        })
    }

    /// A page cursor: this token, narrowed to one read with these filters,
    /// for five minutes from `now`, holding where the last page ended
    /// (`after`, base64url). Only a token with the right to read makes one.
    pub fn cursor(&self, scope: ReadScope, filters: &[u8; 32], now: i64, after: Option<&str>) -> R<Token> {
        if !self.rights.contains(&Action::Read) {
            return Err(AuthzError::new("token", "only a token with the right to read makes page cursors"));
        }
        if after.is_some_and(|a| a.len() > PAGE_MAX || !a.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')) {
            return Err(AuthzError::new("token", "a page's place is base64url, 1 KiB at most"));
        }
        self.attenuate(&Narrowing::Cursor { scope, filters: *filters, until: now.saturating_add(CURSOR_MS), after: after.map(str::to_string) })
    }

    /// A page cursor's place and when it ends: where the last page ended
    /// (empty for none) and the end its last block names, as data the
    /// holder wrote. What the cursor allows is `decide`'s.
    pub fn page(&self) -> Option<(String, i64)> {
        let last = self.biscuit.block_count().checked_sub(1).filter(|n| *n > 0)?;
        let source = self.biscuit.print_block_source(last).ok()?;
        let line = source.split(";\n").map(str::trim).find(|l| l.starts_with("page(\""))?.trim_end_matches(';');
        let (after, until) = line.strip_prefix("page(\"")?.strip_suffix(')')?.split_once("\", ")?;
        if after.len() > PAGE_MAX || !after.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
            return None;
        }
        Some((after.to_string(), until.parse().ok()?))
    }

    /// A token from its text, verified against the roots the ground holds
    /// at `now`: refused when the prefix isn't `prefix`, the root is
    /// unknown, uncertified or out of its time, any of its ids is revoked,
    /// it expired, or it isn't a token minted as here. An actor grant of
    /// XenoNet's (`Schema::XENONET`).
    pub fn parse(text: &str, prefix: &str, ground: &dyn Ground, now: i64) -> R<Token> {
        Token::parse_with(text, prefix, &Schema::XENONET, ground, now)
    }

    /// The same, for a grant of `schema`'s kind.
    pub fn parse_with(text: &str, prefix: &str, schema: &Schema, ground: &dyn Ground, now: i64) -> R<Token> {
        check_prefix(prefix)?;
        let body = text.strip_prefix(prefix).ok_or_else(|| refused(format!("that isn't a token that starts {prefix}")))?;
        if body.len() > TEXT_MAX {
            return Err(refused("that token is too long"));
        }
        let bytes = unb64(body).ok_or_else(|| refused("that token isn't base64url"))?;
        let unverified = UnverifiedBiscuit::from(&bytes).map_err(|_| refused("that isn't a token"))?;
        let key_id = unverified.root_key_id().ok_or_else(|| refused("that token names no root"))?;
        let mut why = AuthzError::new("root", "that token's root isn't one this machine knows");
        for cert in ground.token_roots(key_id) {
            if cert.key_id() != key_id {
                continue;
            }
            let Some(machine_key) = ground.signing_key(&cert.machine) else {
                why = AuthzError::new("root", format!("{} isn't a machine this one knows the key of", cert.machine));
                continue;
            };
            if let Err(e) = cert.verify(&machine_key, now) {
                why = e;
                continue;
            }
            match Biscuit::from_with_limits(&bytes, cert.biscuit_key()?, &takes()) {
                Ok(biscuit) => return Token::read(biscuit, cert, schema, ground, now),
                Err(BiscuitError::Format(Format::BlockLimit { .. })) => return Err(refused("that token is narrowed by more than a comparison")),
                Err(_) => why = AuthzError::new("root", "that token isn't signed by its root"),
            }
        }
        Err(why)
    }

    // A verified Biscuit, read: revocation, the authority block's shape,
    // whom it's for and until when.
    fn read(biscuit: Biscuit, root: RootCertificate, schema: &Schema, ground: &dyn Ground, now: i64) -> R<Token> {
        if biscuit.revocation_identifiers().iter().any(|id| ground.revoked(id)) {
            return Err(AuthzError::new("revoked", "that token was revoked"));
        }
        let source = biscuit.print_block_source(0).map_err(|_| refused("that token's authority can't be read"))?;
        let mut expiry = 0;
        for line in source.split(";\n").map(str::trim).filter(|l| !l.is_empty()) {
            let line = line.trim_end_matches(';');
            if line == EXPIRY {
                expiry += 1;
                continue;
            }
            let room = |f: &str| match f {
                "key" => schema.key,
                "forward" => schema.forward,
                _ => true,
            };
            let fact = FACTS.iter().copied().filter(|f| room(f)).any(|f| line.strip_prefix(f).is_some_and(|rest| rest.starts_with('(') && rest.ends_with(')')));
            if !fact || line.contains("<-") || line.contains('$') || line.contains(',') {
                return Err(refused("that token's authority holds more than XenoNet mints"));
            }
        }
        if expiry != 1 {
            return Err(refused("that token's authority holds more than XenoNet mints"));
        }
        let mut a = AuthorizerBuilder::new().set_limits(limits()).build(&biscuit).map_err(|e| refused(format!("that token couldn't be read: {e}")))?;
        let machine = MachineId::new(&one(values::<String>(&mut a, "machine")?, "machine")?)?;
        if machine != root.machine {
            return Err(refused(format!("that token speaks for {machine}, and its root for {}", root.machine)));
        }
        let bearer = Bearer { slug: ActorSlug::new(&one(values::<String>(&mut a, "actor")?, "actor")?)?, machine };
        let network = match values::<String>(&mut a, "network")? {
            v if v.is_empty() => None,
            v => Some(NetworkId::new(&one(v, "network")?)?),
        };
        let mut rights = Vec::new();
        for r in values::<String>(&mut a, "right")? {
            let right = Action::parse(&r).filter(|r| schema.allows(*r)).ok_or_else(|| refused(format!("{r} isn't a right")))?;
            rights.push(right);
        }
        let optional = |a: &mut biscuit_auth::Authorizer, name: &str, ok: fn(&str) -> bool| -> R<Option<String>> {
            match values::<String>(a, name)? {
                v if v.is_empty() => Ok(None),
                v => Some(one(v, name)?).filter(|x| ok(x)).map(Some).ok_or_else(|| refused(format!("that token's {name} isn't one"))),
            }
        };
        let key = optional(&mut a, "key", is_signing_key_id)?;
        let forward = optional(&mut a, "forward", is_alpn)?;
        rights.sort();
        let until = from_date(one(values::<SystemTime>(&mut a, "expires")?, "end")?);
        if until / 1000 < now / 1000 {
            return Err(AuthzError::new("expired", "that token expired"));
        }
        Ok(Token { biscuit, root, bearer, network, rights, until, key, forward })
    }

    /// Runs the token's Datalog for `request`: its own checks (expiry,
    /// narrowings) must pass, and it must hold the action's right, with the
    /// right to use the gateway when it came through the gateway or A2A.
    /// Facts from the request are the ambient ones; an appended block's
    /// facts never reach these policies, which trust the authority alone.
    pub(crate) fn authorize(&self, request: &Request) -> Result<(), String> {
        let build = || -> Result<biscuit_auth::Authorizer, BiscuitError> {
            let mut b = AuthorizerBuilder::new()
                .fact(fact("time", &[to_date(request.at())]))?
                .fact(fact("action", &[string(request.action().as_str())]))?
                .fact(fact("door", &[string(request.door().as_str())]))?;
            if let Act::Read { scope, filters } = request.act() {
                b = b.fact(fact("op", &[string(scope.as_str())]))?;
                if let Some(f) = filters {
                    b = b.fact(fact("filters", &[string(&hex(f))]))?;
                }
            }
            b.policy("allow if action($a), right($a), door(\"local\")")?
                .policy("allow if action($a), right($a), door(\"network\")")?
                .policy("allow if action($a), right($a), right(\"use-gateway\")")?
                .set_limits(limits())
                .build(&self.biscuit)
        };
        let mut a = build().map_err(|e| format!("the token couldn't be checked: {e}"))?;
        match a.authorize() {
            Ok(_) => Ok(()),
            Err(BiscuitError::FailedLogic(Logic::Unauthorized { checks, .. } | Logic::NoMatchingPolicy { checks })) if !checks.is_empty() => Err(failed(&checks)),
            Err(BiscuitError::FailedLogic(_)) if matches!(request.door(), Door::Gateway | Door::A2a) => {
                Err(format!("the token has no right to {} through the gateway", request.action().as_str()))
            }
            Err(BiscuitError::FailedLogic(_)) => Err(format!("the token has no right to {}", request.action().as_str())),
            Err(e) => Err(format!("the token couldn't be checked: {e}")),
        }
    }
}

// Words for the first of the token's checks that failed.
fn failed(checks: &[FailedCheck]) -> String {
    match checks.first() {
        Some(FailedCheck::Block(c)) if c.block_id == 0 && c.rule == EXPIRY => "the token expired".into(),
        Some(FailedCheck::Block(c)) => format!("the token is narrowed: {}", c.rule),
        Some(FailedCheck::Authorizer(c)) => format!("the token fails {}", c.rule),
        None => "the token's checks failed".into(),
    }
}

fn check_prefix(prefix: &str) -> R<()> {
    if prefix.is_empty() || prefix.len() > 32 || !prefix.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_') {
        return Err(AuthzError::new("token", format!("{prefix:?} isn't a token prefix")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Consent, Device, PersonId, Settings, StandingGrant};
    use xenonet_id::sign::{KeyHome, SeedSigner};

    const NOW: i64 = 1_800_000_000_000;

    // A ground that knows one machine and its one root.
    struct One {
        machine: MachineId,
        key: VerifyingKey,
        cert: RootCertificate,
    }

    impl Ground for One {
        fn own_machine(&self) -> &MachineId {
            &self.machine
        }
        fn sees(&self, _: &NetworkId, _: Option<&crate::ProjectId>) -> bool {
            false
        }
        fn sees_actor(&self, _: &NetworkId, _: &ActorSlug) -> bool {
            false
        }
        fn session_confined(&self, _: &crate::SessionId) -> bool {
            false
        }
        fn role(&self, _: &NetworkId, _: &MachineId) -> Option<crate::Role> {
            None
        }
        fn settings(&self, _: Option<&NetworkId>) -> Settings {
            Settings::default()
        }
        fn own_person(&self) -> Option<PersonId> {
            None
        }
        fn device(&self, _: &PersonId, _: &crate::DeviceId) -> Option<Device> {
            None
        }
        fn revoked(&self, _: &[u8]) -> bool {
            false
        }
        fn token_roots(&self, key_id: u32) -> Vec<RootCertificate> {
            (self.cert.key_id() == key_id).then(|| self.cert.clone()).into_iter().collect()
        }
        fn signing_key(&self, machine: &MachineId) -> Option<VerifyingKey> {
            (machine == &self.machine).then(|| self.key.clone())
        }
        fn consent(&self, _: &crate::SessionId) -> Consent {
            Consent::default()
        }
        fn device_of(&self, _: &MachineId) -> Option<crate::DeviceId> {
            None
        }
        fn delegations(&self) -> Vec<StandingGrant> {
            Vec::new()
        }
        fn allow_scope(&self, _: &[u8]) -> Option<crate::AllowScope> {
            None
        }
        fn ask(&self, _: &crate::AskId) -> Option<crate::Asked> {
            None
        }
        fn governance_synced_at(&self) -> Option<i64> {
            None
        }
    }

    fn world() -> (TokenRoot, One) {
        let signer = SeedSigner::from_seed(&[1; 32], KeyHome::File).unwrap();
        let machine = MachineId::new("m1").unwrap();
        let root = TokenRoot::new(machine.clone(), &signer, NOW - 1000, NOW + 3_600_000).unwrap();
        let one = One { machine, key: signer.public(), cert: root.certificate().clone() };
        (root, one)
    }

    // A token whose authority is `code`, signed by the certified root, as a
    // rogue or buggy minter might make it.
    fn crafted(root: &TokenRoot, code: &str) -> String {
        let b = Biscuit::builder().root_key_id(root.cert.key_id()).code(code).unwrap().build(&root.pair).unwrap();
        format!("{ACTOR_PREFIX}{}", b64(&b.to_vec().unwrap()))
    }

    const GOOD: &str = r#"actor("muse"); machine("m1"); right("message"); expires(2027-01-15T08:00:00Z); check if time($time), expires($until), $time <= $until;"#;

    #[test]
    fn the_authority_block_is_exactly_what_is_minted() {
        let (root, one) = world();
        // What mint writes reads back, and so does the same by hand.
        let minted = root.mint_actor(&ActorGrant { actor: ActorSlug::new("muse").unwrap(), network: None, rights: vec![Action::Message], until: NOW + 1000 }).unwrap();
        assert_eq!(minted.biscuit.print_block_source(0).unwrap().lines().last(), Some(format!("{EXPIRY};").as_str()));
        Token::parse(&minted.encode(ACTOR_PREFIX).unwrap(), ACTOR_PREFIX, &one, NOW).unwrap();
        Token::parse(&crafted(&root, GOOD), ACTOR_PREFIX, &one, NOW).unwrap();
        // A rule that would make any right, a fact of the request's, a
        // second machine, a fact with two terms, a missing or second end,
        // a fact XenoNet doesn't mint: all refused.
        for code in [
            GOOD.replace(r#"right("message");"#, r"right($a) <- action($a);"),
            GOOD.replace(r#"right("message");"#, r#"door("local");"#),
            GOOD.replace(r#"machine("m1");"#, r#"machine("m1"); machine("m2");"#),
            GOOD.replace(r#"right("message");"#, r#"right("message", "m2");"#),
            GOOD.replace("check if time($time), expires($until), $time <= $until;", ""),
            GOOD.replace("check if time($time), expires($until), $time <= $until;", "check if true;"),
            GOOD.replace(r#"actor("muse");"#, r#"actor("muse"); revision(1);"#),
            GOOD.replace(r#"machine("m1");"#, r#"machine("m2");"#),
            GOOD.replace(r#"right("message");"#, r#"right("fly");"#),
            GOOD.replace(r#"actor("muse");"#, r#"actor("two words");"#),
        ] {
            assert!(Token::parse(&crafted(&root, &code), ACTOR_PREFIX, &one, NOW).is_err(), "{code}");
        }
        // The optional facts: once each, of their form, where the schema
        // has room.
        let key = r#"key("xns1_aaaqeayeaudaocajbifqydiob4ibceqt");"#;
        let with_key = GOOD.replace(r#"right("message");"#, &format!(r#"right("message"); {key}"#));
        assert_eq!(Token::parse(&crafted(&root, &with_key), ACTOR_PREFIX, &one, NOW).unwrap().key(), Some("xns1_aaaqeayeaudaocajbifqydiob4ibceqt"));
        let ctx = GOOD.replace(r#"right("message");"#, &format!(r#"right("ctx-read"); {key} forward("xenolith/sync/2");"#));
        assert_eq!(Token::parse(&crafted(&root, &ctx), ACTOR_PREFIX, &one, NOW).unwrap().forward(), Some("xenolith/sync/2"));
        assert!(Token::parse_with(&crafted(&root, &ctx), ACTOR_PREFIX, &Schema::XENOLITH, &one, NOW).is_err(), "Xenolith's grants forward nothing");
        assert!(Token::parse_with(&crafted(&root, &ctx.replace(r#" forward("xenolith/sync/2");"#, "")), ACTOR_PREFIX, &Schema::XENOLITH, &one, NOW).is_ok());
        for code in [
            with_key.replace("xns1_aaaqeayeaudaocajbifqydiob4ibceqt", "xnk1_aaaqeayeaudaocajbifqydiob4ibceqt"),
            with_key.replace(key, &format!("{key} {}", key.replace("aaaq", "baaq"))),
            GOOD.replace(r#"right("message");"#, r#"right("message"); forward("Two Words");"#),
            GOOD.replace(r#"right("message");"#, r#"right("message"); forward("a", "b");"#),
        ] {
            assert!(Token::parse(&crafted(&root, &code), ACTOR_PREFIX, &one, NOW).is_err(), "{code}");
        }
    }

    #[test]
    fn a_holders_block_cant_add_rights() {
        let (root, one) = world();
        let token = root.mint_actor(&ActorGrant { actor: ActorSlug::new("muse").unwrap(), network: None, rights: vec![Action::Message], until: NOW + 1000 }).unwrap();
        // The holder appends facts of its own: they never reach the
        // authorizer's policies, which trust the authority block alone.
        let widened = token.biscuit.append(BlockBuilder::new().code(r#"right("start"); right("use-gateway"); door("local");"#).unwrap()).unwrap();
        let text = format!("{ACTOR_PREFIX}{}", b64(&widened.to_vec().unwrap()));
        let parsed = Token::parse(&text, ACTOR_PREFIX, &one, NOW).unwrap();
        assert_eq!(parsed.rights(), &[Action::Message]);
        let actor = crate::Principal::Actor { slug: ActorSlug::new("muse").unwrap(), machine: MachineId::new("m1").unwrap() };
        let run = crate::Resource::Run { machine: MachineId::new("m1").unwrap(), app: crate::AppId::new("claude").unwrap(), folder: crate::Folder::new("/w").unwrap() };
        let start = Act::Start { app: crate::AppId::new("claude").unwrap(), folder: crate::Folder::new("/w").unwrap(), mode: crate::StartMode::Asks, confine: None };
        let r = Request::new(actor.clone(), run, start, Door::Local, NOW, None);
        assert!(parsed.authorize(&r).is_err());
        let r = Request::new(actor, crate::Resource::Machine(MachineId::new("m1").unwrap()), Act::Message, Door::Gateway, NOW, None);
        assert!(parsed.authorize(&r).is_err(), "no gateway right from a holder's block");
    }

    // One step can cost much: a regular expression is compiled at each, so
    // a holder's block with one is refused before any Datalog runs, and so
    // is one with a closure.
    #[test]
    fn a_holders_block_brings_no_regular_expression_or_closure() {
        let (root, one) = world();
        let token = root.mint_actor(&ActorGrant { actor: ActorSlug::new("muse").unwrap(), network: None, rights: vec![Action::Read], until: NOW + 1000 }).unwrap();
        let with = |code: &str| {
            let text = format!("{ACTOR_PREFIX}{}", b64(&token.biscuit.append(BlockBuilder::new().code(code).unwrap()).unwrap().to_vec().unwrap()));
            Token::parse(&text, ACTOR_PREFIX, &one, NOW).map(|_| ())
        };
        for code in [r#"check if "aaaa".matches("(a{100}){50}");"#, "check if [1, 2].any($a -> $a > 1);"] {
            assert_eq!(with(code).unwrap_err().code, "token", "{code}");
        }
        assert_eq!(with(r#"check if action($a), $a != "message";"#), Ok(()));
    }

    // The step cap: what bounds a decision, the same on every machine.
    #[test]
    fn a_decisions_work_is_bounded_by_steps_not_time() {
        let (root, one) = world();
        let actor = ActorSlug::new("muse").unwrap();
        let mut token = root.mint_actor(&ActorGrant { actor: actor.clone(), network: None, rights: Action::ALL.to_vec(), until: NOW + 1000 }).unwrap();
        let ask = |t: &Token| {
            let who = crate::Principal::Actor { slug: actor.clone(), machine: MachineId::new("m1").unwrap() };
            t.authorize(&Request::new(who, crate::Resource::Machine(MachineId::new("m1").unwrap()), Act::Message, Door::Local, NOW, None))
        };
        // A block a holder appended whose check tries every four of its facts:
        // refused at the cap, not after the seconds the time cap allows.
        let facts = (0..60).map(|n| format!("n({n});")).collect::<Vec<_>>().join(" ");
        let slow = BlockBuilder::new().code(format!("{facts} check if n($a), n($b), n($c), n($d), $a + $b + $c + $d < 0;")).unwrap();
        let slow = format!("{ACTOR_PREFIX}{}", b64(&token.biscuit.append(slow).unwrap().to_vec().unwrap()));
        let why = ask(&Token::parse(&slow, ACTOR_PREFIX, &one, NOW).unwrap()).unwrap_err();
        assert!(why.contains("steps"), "{why}");
        // A grant with every right, narrowed until its text is as long as one
        // may be, is far below it.
        loop {
            let next = token.attenuate(&Narrowing::Actions(Action::ALL.to_vec())).unwrap();
            if next.encode(ACTOR_PREFIX).unwrap().len() > TEXT_MAX {
                break;
            }
            token = next;
        }
        let long = Token::parse(&token.encode(ACTOR_PREFIX).unwrap(), ACTOR_PREFIX, &one, NOW).unwrap();
        assert_eq!(ask(&long), Ok(()));
    }
}
