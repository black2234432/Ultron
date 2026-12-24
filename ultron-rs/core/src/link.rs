//! The private line between the owner's PCs: everything is encrypted (Noise XX), each PC has its own key, and only PCs that
//! were paired with a code are answered. It never leaves home: other addresses than those of a home network are refused.
use anyhow::{bail, ensure, Context as _, Result};
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use spake2::{Ed25519Group, Identity, Password, Spake2};
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::time::Duration;

/// Where the other PCs knock (another one is taken when it is busy: they find it by themselves).
pub const PORT: u16 = 48651;
const PATTERN: &str = "Noise_XX_25519_ChaChaPoly_SHA256";
const PROLOGUE: &[u8] = b"ultron-home-1";
/// The most in one encrypted piece (Noise allows 65535 with its 16 bytes of seal).
const PIECE: usize = 60_000;
/// The longest message between two linked PCs, and from one that isn't linked (yet).
pub const LONGEST: usize = 24 << 20;
const STRANGER: usize = 4096;
/// A PC that says nothing for this long is gone (one that is thinking says "still here" every 2 seconds).
const SILENCE: Duration = Duration::from_secs(8);

/// This PC's own key.
#[derive(Clone)]
pub struct Keys {
    pub private: Vec<u8>,
    pub public: Vec<u8>,
}

impl Keys {
    pub fn new() -> Result<Self> {
        let k = snow::Builder::new(PATTERN.parse()?).generate_keypair()?;
        Ok(Self { private: k.private, public: k.public })
    }
    pub fn id(&self) -> String {
        id_of(&self.public)
    }
}

/// The short name of a key.
pub fn id_of(public: &[u8]) -> String {
    Sha256::digest(public).iter().take(8).map(|b| format!("{b:02x}")).collect()
}

pub fn b64(b: &[u8]) -> String {
    B64.encode(b)
}
pub fn unb64(s: &str) -> Vec<u8> {
    B64.decode(s).unwrap_or_default()
}

/// Is this an address of a home network (or of this PC)?
pub fn at_home(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => a.is_private() || a.is_loopback() || a.is_link_local(),
        IpAddr::V6(a) => match a.to_ipv4_mapped() {
            Some(a) => at_home(&IpAddr::V4(a)),
            None => a.is_loopback() || a.is_unicast_link_local() || a.is_unique_local(),
        },
    }
}

/// An open line to another PC.
pub struct Line {
    tcp: TcpStream,
    noise: snow::TransportState,
    /// the other PC's key
    pub peer: Vec<u8>,
    /// the same on both ends, and different for every line: someone in the middle can't have it the same on both sides
    seal: Vec<u8>,
    /// the longest message accepted
    pub room: usize,
}

fn put(tcp: &mut TcpStream, b: &[u8]) -> Result<()> {
    let mut out = Vec::with_capacity(b.len() + 2);
    out.extend((b.len() as u16).to_be_bytes());
    out.extend(b);
    tcp.write_all(&out).context("the line was cut")
}
fn get(tcp: &mut TcpStream, most: usize) -> Result<Vec<u8>> {
    let mut n = [0; 2];
    tcp.read_exact(&mut n).context("no answer")?;
    let n = u16::from_be_bytes(n) as usize;
    ensure!(n <= most, "not an Ultron");
    let mut b = vec![0; n];
    tcp.read_exact(&mut b).context("the line was cut")?;
    Ok(b)
}

impl Line {
    /// Calls another PC. `key`: the one it must have (None: a PC that isn't linked yet).
    pub fn call(addr: SocketAddr, me: &Keys, key: Option<&[u8]>) -> Result<Self> {
        ensure!(at_home(&addr.ip()), "that address isn't on your home network");
        let tcp = TcpStream::connect_timeout(&addr, Duration::from_millis(1500)).context("no answer")?;
        let line = Self::greet(tcp, me, true)?;
        ensure!(key.is_none_or(|k| k == line.peer), "another PC answered");
        Ok(line)
    }
    pub fn answer(tcp: TcpStream, me: &Keys) -> Result<Self> {
        ensure!(at_home(&tcp.peer_addr()?.ip()), "not from home");
        Self::greet(tcp, me, false)
    }

    fn greet(mut tcp: TcpStream, me: &Keys, first: bool) -> Result<Self> {
        tcp.set_nodelay(true)?;
        tcp.set_read_timeout(Some(SILENCE))?;
        tcp.set_write_timeout(Some(SILENCE))?;
        let b = snow::Builder::new(PATTERN.parse()?).prologue(PROLOGUE)?.local_private_key(&me.private)?;
        let mut h = if first { b.build_initiator()? } else { b.build_responder()? };
        let mut buf = vec![0; 1024];
        while !h.is_handshake_finished() {
            if h.is_my_turn() {
                let n = h.write_message(&[], &mut buf)?;
                put(&mut tcp, &buf[..n])?;
            } else {
                let m = get(&mut tcp, 512)?;
                h.read_message(&m, &mut buf)?;
            }
        }
        let peer = h.get_remote_static().context("no key")?.to_vec();
        let seal = h.get_handshake_hash().to_vec();
        Ok(Self { tcp, noise: h.into_transport_mode()?, peer, seal, room: STRANGER })
    }

    fn piece(&mut self, kind: u8, part: &[u8]) -> Result<()> {
        let mut plain = Vec::with_capacity(part.len() + 1);
        plain.push(kind);
        plain.extend(part);
        let mut out = vec![0; plain.len() + 16];
        let n = self.noise.write_message(&plain, &mut out)?;
        put(&mut self.tcp, &out[..n])
    }
    pub fn send(&mut self, v: &Value) -> Result<()> {
        let text = v.to_string();
        let mut parts = text.as_bytes().chunks(PIECE).peekable();
        while let Some(p) = parts.next() {
            self.piece(parts.peek().is_none() as u8, p)?; // 0: more to come, 1: the end
        }
        Ok(())
    }
    /// "Still here", while the answer is being worked out.
    pub fn alive(&mut self) -> Result<()> {
        self.piece(2, &[])
    }
    pub fn hear(&mut self) -> Result<Value> {
        let mut all: Vec<u8> = vec![];
        let mut plain = vec![0; 65535];
        loop {
            let m = get(&mut self.tcp, 65535)?;
            let n = self.noise.read_message(&m, &mut plain)?;
            match plain[..n].first() {
                Some(2) => continue,
                Some(&k @ (0 | 1)) => {
                    all.extend(&plain[1..n]);
                    ensure!(all.len() <= self.room, "too long");
                    if k == 1 {
                        return Ok(serde_json::from_slice(&all)?);
                    }
                }
                _ => bail!("not an Ultron"),
            }
        }
    }

    // ------------------------------------------------------------------ pairing with a code
    // SPAKE2: someone listening, or pretending to be the other PC, gets one guess per try and learns nothing else.

    fn proof(&self, key: &[u8], who: &str) -> String {
        let mut h = Sha256::new();
        for part in [key, who.as_bytes(), &self.seal] {
            h.update((part.len() as u64).to_be_bytes());
            h.update(part);
        }
        b64(&h.finalize())
    }
    /// On the PC where the code is typed. The other PC's name when the code is right.
    pub fn pair(&mut self, code: &str, my_name: &str) -> Result<String> {
        let (st, mine) = Spake2::<Ed25519Group>::start_a(&Password::new(code), &Identity::new(b"types"), &Identity::new(b"shows"));
        self.send(&json!({"do": "pair", "half": b64(&mine)}))?;
        let r = self.hear()?;
        if let Some(e) = r["error"].as_str() {
            bail!("{e}");
        }
        let key = st.finish(&unb64(r["half"].as_str().unwrap_or(""))).ok().context("wrong_code")?;
        self.send(&json!({"proof": self.proof(&key, "types"), "name": my_name}))?;
        let r = self.hear()?;
        ensure!(same(r["proof"].as_str().unwrap_or(""), &self.proof(&key, "shows")), "wrong_code");
        Ok(r["name"].as_str().unwrap_or("PC").to_string())
    }
    /// On the PC that shows the code, after `{"do": "pair"}` arrived. The other PC's name when it knew the code.
    pub fn paired(&mut self, ask: &Value, code: &str, my_name: &str) -> Result<String> {
        let (st, mine) = Spake2::<Ed25519Group>::start_b(&Password::new(code), &Identity::new(b"types"), &Identity::new(b"shows"));
        let key = st.finish(&unb64(ask["half"].as_str().unwrap_or(""))).ok().context("wrong_code")?;
        self.send(&json!({"half": b64(&mine)}))?;
        let r = self.hear()?;
        if !same(r["proof"].as_str().unwrap_or(""), &self.proof(&key, "types")) {
            self.send(&json!({"error": "wrong_code"}))?;
            bail!("wrong_code");
        }
        self.send(&json!({"proof": self.proof(&key, "shows"), "name": my_name}))?;
        Ok(r["name"].as_str().unwrap_or("PC").to_string())
    }
}

/// Compared without stopping at the first difference.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

/// Six digits, none more likely than another.
pub fn new_code() -> Result<String> {
    loop {
        let mut b = [0; 4];
        getrandom::fill(&mut b).map_err(|e| anyhow::anyhow!("{e}"))?;
        let n = u32::from_le_bytes(b);
        if n < 4_294_000_000 {
            return Ok(format!("{:06}", n % 1_000_000));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    /// Two ends of a line, on this PC.
    fn line(a: &Keys, b: &Keys) -> (Line, Line) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = l.local_addr().unwrap();
        let b = b.clone();
        let t = std::thread::spawn(move || Line::answer(l.accept().unwrap().0, &b).unwrap());
        (Line::call(at, a, None).unwrap(), t.join().unwrap())
    }

    #[test]
    fn talks_encrypted() {
        let (a, b) = (Keys::new().unwrap(), Keys::new().unwrap());
        let (mut x, mut y) = line(&a, &b);
        assert_eq!((&x.peer, &y.peer), (&b.public, &a.public));
        assert_eq!(x.seal, y.seal);
        // a long message goes in pieces, and "still here" isn't a message
        let long = json!({"text": "é".repeat(200_000)});
        y.room = LONGEST;
        let sent = long.clone();
        let t = std::thread::spawn(move || { x.alive().unwrap(); x.send(&sent).unwrap(); x });
        assert_eq!(y.hear().unwrap(), long);
        let mut x = t.join().unwrap();
        // a PC that isn't linked can't fill the memory
        let t = std::thread::spawn(move || { let _ = y.send(&long); });
        assert!(x.hear().unwrap_err().to_string().contains("too long"));
        drop(x);
        t.join().unwrap();
    }

    #[test]
    fn pairs_with_the_right_code_only() {
        let (a, b) = (Keys::new().unwrap(), Keys::new().unwrap());
        let pair = |typed: &'static str| {
            let (mut x, mut y) = line(&a, &b);
            let t = std::thread::spawn(move || { let ask = y.hear().unwrap(); y.paired(&ask, "482913", "Office") });
            (x.pair(typed, "Laptop"), t.join().unwrap())
        };
        let (x, y) = pair("482913");
        assert_eq!((x.unwrap().as_str(), y.unwrap().as_str()), ("Office", "Laptop"));
        let (x, y) = pair("482914");
        assert_eq!((x.unwrap_err().to_string().as_str(), y.unwrap_err().to_string().as_str()), ("wrong_code", "wrong_code"));
    }

    /// Someone between the two PCs passes the messages on: the proofs are tied to each line, so it doesn't work.
    #[test]
    fn nobody_in_the_middle() {
        let (a, b, m) = (Keys::new().unwrap(), Keys::new().unwrap(), Keys::new().unwrap());
        let (mut x, mut m1) = line(&a, &m);
        let (mut m2, mut y) = line(&m, &b);
        let tx = std::thread::spawn(move || x.pair("111222", "Laptop"));
        let ty = std::thread::spawn(move || { let ask = y.hear().unwrap(); y.paired(&ask, "111222", "Office") });
        m2.send(&m1.hear().unwrap()).unwrap();
        m1.send(&m2.hear().unwrap()).unwrap();
        m2.send(&m1.hear().unwrap()).unwrap();
        m1.send(&m2.hear().unwrap()).unwrap();
        assert!(tx.join().unwrap().is_err() && ty.join().unwrap().is_err());
    }

    #[test]
    fn only_at_home() {
        for (ip, home) in [("192.168.1.4", true), ("10.0.0.2", true), ("127.0.0.1", true), ("fe80::1", true), ("fd00::1", true), ("::ffff:192.168.1.4", true),
                           ("8.8.8.8", false), ("172.32.0.1", false), ("2001:4860::1", false), ("::ffff:8.8.8.8", false)] {
            assert_eq!(at_home(&ip.parse().unwrap()), home, "{ip}");
        }
        let k = Keys::new().unwrap();
        assert!(Line::call("8.8.8.8:1".parse().unwrap(), &k, None).is_err());
        assert_eq!(new_code().unwrap().len(), 6);
    }
}
