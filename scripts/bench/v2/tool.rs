// Runs on the phone or the laptop during a benchmark. No parts from others, one file.
//   tool sample <file> <seconds, 0 = until the stop file> <stop file> <user ids to always list, a,b or ->     every process each second
//   tool hit <host:port> <list: name TAB method TAB path TAB body> <times each>                              one kept connection, like an app
//   tool stream <host:port> <path> <viewers> <seconds> <bytes a second each, 0 = as fast as possible>        many viewers at once
//   tool serve <port> <seconds>        tool get <host:port> <seconds> <connections>                          the speed of the Wi-Fi alone
// The sign-in token is read from the variable BENCH_TOKEN, so that it is not in the list of processes.
use std::{collections::{HashMap, HashSet}, env, fs, io::{BufRead, BufReader, Error, ErrorKind, Read, Result, Write}, net::{TcpListener, TcpStream}, os::unix::fs::MetadataExt, path::Path, thread, time::{Duration, Instant}};

// ---- requests
struct C { r: BufReader<TcpStream>, host: String, auth: String }
fn bad(s: impl Into<String>) -> Error { Error::new(ErrorKind::Other, s.into()) }
impl C {
    fn new(host: &str, token: &str, device: &str) -> Result<C> {
        let s = TcpStream::connect(host)?; s.set_nodelay(true)?; s.set_read_timeout(Some(Duration::from_secs(30)))?;
        Ok(C { r: BufReader::with_capacity(1 << 16, s), host: host.into(), auth: format!("Authorization: MediaBrowser Client=\"Bench\", Device=\"Bench\", DeviceId=\"{device}\", Version=\"2\", Token=\"{token}\"\r\n") })
    }
    fn send(&mut self, m: &str, p: &str, extra: &str, body: &str) -> Result<()> {
        let t = if body.is_empty() { "" } else { "Content-Type: application/json\r\n" };
        let q = format!("{m} {p} HTTP/1.1\r\nHost: {}\r\nAccept: */*\r\n{}{extra}{t}Content-Length: {}\r\n\r\n{body}", self.host, self.auth, body.len()); self.r.get_mut().write_all(q.as_bytes())
    }
    fn line(&mut self) -> Result<String> { let mut s = String::new(); if self.r.read_line(&mut s)? == 0 { return Err(bad("closed")) } Ok(s.trim_end().into()) }
    /// status, length or None when it comes in chunks, whether the server closes
    fn head(&mut self) -> Result<(u16, Option<u64>, bool)> {
        let s: u16 = self.line()?.split(' ').nth(1).and_then(|x| x.parse().ok()).unwrap_or(0); let (mut n, mut close) = (Some(0), false);
        loop { let l = self.line()?.to_ascii_lowercase(); if l.is_empty() { return Ok((s, n, close)) } if let Some(x) = l.strip_prefix("content-length:") { n = x.trim().parse().ok() } if l.starts_with("transfer-encoding:") && l.contains("chunked") { n = None } if l.starts_with("connection:") && l.contains("close") { close = true } }
    }
    fn eat(&mut self, mut n: u64) -> Result<()> { let mut b = vec![0u8; 1 << 16]; while n > 0 { let m = (n as usize).min(b.len()); let k = self.r.read(&mut b[..m])?; if k == 0 { return Err(bad("cut off")) } n -= k as u64 } Ok(()) }
    fn body(&mut self, n: Option<u64>) -> Result<u64> { if let Some(n) = n { self.eat(n)?; return Ok(n) } let mut t = 0; loop { let k = u64::from_str_radix(self.line()?.split(';').next().unwrap_or(""), 16).map_err(|_| bad("chunk"))?; if k == 0 { while !self.line()?.is_empty() {} return Ok(t) } self.eat(k)?; self.line()?; t += k } }
}
fn hit(host: &str, list: &str, times: usize, token: &str) -> Result<()> {
    let mut c = C::new(host, token, "bench-hit")?;
    for l in fs::read_to_string(list)?.lines().filter(|l| !l.is_empty()) {
        let f: Vec<&str> = l.split('\t').collect(); let (mut ms, mut ok, mut size) = (vec![], 0, 0);
        for i in 0..times + 3 {
            let t = Instant::now(); c.send(f[1], f[2], "", f.get(3).unwrap_or(&""))?; let (s, n, close) = c.head()?; size = c.body(n)?; let e = t.elapsed().as_secs_f64() * 1e3;
            if close { c = C::new(host, token, "bench-hit")? } if i >= 3 { ms.push(e); if (200..300).contains(&s) { ok += 1 } }
        }
        ms.sort_by(f64::total_cmp); println!("{}\t{ok}\t{times}\t{size}\t{:.2}\t{:.2}\t{:.2}", f[0], ms[times / 2], ms[(times * 95 / 100).min(times - 1)], ms[times - 1]);
    }
    Ok(())
}
/// bytes, first byte (ms), most behind the wanted speed (s), seconds
fn watch(host: &str, path: &str, token: &str, me: usize, secs: f64, rate: f64) -> Result<(u64, f64, f64, f64)> {
    let mut c = C::new(host, token, &format!("bench-{me}"))?; let t0 = Instant::now(); let (mut got, mut first, mut late) = (0u64, 0.0, 0.0f64); let mut b = vec![0u8; 1 << 16];
    while t0.elapsed().as_secs_f64() < secs {
        c.send("GET", path, "Range: bytes=0-\r\n", "")?; let (s, len, close) = c.head()?; if s != 206 && s != 200 { return Err(bad(format!("status {s}"))) }
        if first == 0.0 { first = t0.elapsed().as_secs_f64() * 1e3 } let mut left = len.ok_or_else(|| bad("no length"))?;
        while left > 0 && t0.elapsed().as_secs_f64() < secs { let m = (left as usize).min(b.len()); let k = c.r.read(&mut b[..m])?; if k == 0 { return Err(bad("cut off")) } left -= k as u64; got += k as u64; if rate > 0.0 { let due = got as f64 / rate - t0.elapsed().as_secs_f64(); if due > 0.0 { thread::sleep(Duration::from_secs_f64(due)) } else { late = late.max(-due) } } }
        if left > 0 { break } if close { c = C::new(host, token, &format!("bench-{me}"))? }
    }
    Ok((got, first, late, t0.elapsed().as_secs_f64()))
}
fn stream(host: &str, path: &str, n: usize, secs: f64, rate: f64, token: &str) {
    let r: Vec<_> = thread::scope(|s| (0..n).map(|k| s.spawn(move || watch(host, path, token, k, secs, rate))).collect::<Vec<_>>().into_iter().map(|t| t.join().unwrap()).collect());
    let ok: Vec<_> = r.iter().filter_map(|x| x.as_ref().ok()).collect(); let max = |f: fn(&(u64, f64, f64, f64)) -> f64| ok.iter().map(|x| f(x)).fold(0.0, f64::max);
    for e in r.iter().filter_map(|x| x.as_ref().err()) { eprintln!("{e}") }
    println!("viewers\t{n}\tfailed\t{}\tmb_s\t{:.2}\tfirst_byte_ms\t{:.1}\tbehind_s\t{:.2}\tbytes\t{}", n - ok.len(), ok.iter().map(|x| x.0 as f64 / x.3).sum::<f64>() / 1e6, max(|x| x.1), max(|x| x.2), ok.iter().map(|x| x.0).sum::<u64>());
}
fn serve(port: &str, secs: u64) -> Result<()> {
    let l = TcpListener::bind(format!("0.0.0.0:{port}"))?; thread::spawn(move || { thread::sleep(Duration::from_secs(secs)); std::process::exit(0) });
    // Not zeros, so that nothing on the way can make them smaller
    let mut x = 88172645463325252u64; let b: Vec<u8> = (0..1 << 16).map(|_| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; x as u8 }).collect(); let b = std::sync::Arc::new(b);
    for s in l.incoming().flatten() { let b = b.clone(); thread::spawn(move || { let mut s = s; while s.write_all(&b).is_ok() {} }); } Ok(())
}
fn get(host: &str, secs: f64, n: usize) -> Result<()> {
    let r: Vec<Result<f64>> = thread::scope(|s| (0..n).map(|_| s.spawn(move || { let mut c = TcpStream::connect(host)?; c.set_read_timeout(Some(Duration::from_secs(5)))?; let (t, mut n, mut b) = (Instant::now(), 0usize, vec![0u8; 1 << 16]); while t.elapsed().as_secs_f64() < secs { n += c.read(&mut b)? } Ok(n as f64 / t.elapsed().as_secs_f64()) })).collect::<Vec<_>>().into_iter().map(|t| t.join().unwrap()).collect());
    let mut t = 0.0; for x in r { t += x? } println!("mb_s\t{:.2}", t / 1e6); Ok(())
}

// ---- what every process uses
struct P { ppid: u32, own: u64, kids: u64, rss: u64 }
fn process(pid: u32) -> Option<P> {
    let s = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?; let f: Vec<&str> = s[s.rfind(')')? + 2..].split(' ').collect(); let n = |i: usize| f.get(i).and_then(|x| x.trim().parse::<u64>().ok());
    Some(P { ppid: n(1)? as u32, own: n(11)? + n(12)?, kids: n(13)? + n(14)?, rss: n(21)? })
}
fn who(pid: u32) -> (u32, String) {
    let uid = fs::metadata(format!("/proc/{pid}")).map_or(0, |m| m.uid()); let c = fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default(); let mut n = String::from_utf8_lossy(c.split(|b| *b == 0).next().unwrap_or(&[])).into_owned();
    if n.is_empty() { n = fs::read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default() } let n = n.trim().rsplit(|c| c == '/').next().unwrap_or("").chars().map(|c| if "\t|\n".contains(c) { '_' } else { c }).take(70).collect(); (uid, n)
}
fn number(f: &str) -> i64 { fs::read_to_string(f).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0) }
fn sample(file: &str, secs: f64, stop: &str, always: &str) -> Result<()> {
    let always: HashSet<u32> = always.split(',').filter_map(|x| x.parse().ok()).collect(); let mut out = fs::File::create(file)?; let mut live = fs::File::create(format!("{file}.live"))?;
    let (mut old, mut names, mut kernel): (HashMap<u32, P>, HashMap<u32, (u32, String)>, HashSet<u32>) = Default::default(); let (t0, mut turn, mut before) = (Instant::now(), 0u32, (0u64, 0u64)); let page = 4096 / 1024; // both kinds of device have 4 KB pages
    loop {
        let up: f64 = fs::read_to_string("/proc/uptime")?.split(' ').next().and_then(|x| x.parse().ok()).unwrap_or(0.0);
        let st = fs::read_to_string("/proc/stat")?; let c: Vec<u64> = st.lines().next().unwrap_or("").split_whitespace().skip(1).take(8).filter_map(|x| x.parse().ok()).collect(); let all: u64 = c.iter().sum(); let busy = all - c.get(3).unwrap_or(&0) - c.get(4).unwrap_or(&0);
        let m = fs::read_to_string("/proc/meminfo")?; let mem = |k: &str| m.lines().find_map(|l| l.strip_prefix(k)?.trim().split(' ').next()?.parse::<u64>().ok()).unwrap_or(0);
        if turn % 15 == 0 { kernel.clear() }
        let mut now = HashMap::new();
        for e in fs::read_dir("/proc")?.flatten() { let Some(pid) = e.file_name().to_str().and_then(|x| x.parse::<u32>().ok()) else { continue }; if kernel.contains(&pid) { continue } let Some(p) = process(pid) else { continue }; if pid == 2 || p.ppid == 2 { kernel.insert(pid); continue } now.insert(pid, p); }
        // A process that has ended is counted by its parent; what was seen of it before is taken off again
        let mut gone: HashMap<u32, u64> = HashMap::new(); for (k, p) in &old { if !now.contains_key(k) { *gone.entry(p.ppid).or_default() += p.own + p.kids; names.remove(k); } }
        let mut parts = vec![]; let mut own = 0;
        for (pid, p) in &now {
            let used = match old.get(pid) { Some(o) if p.own >= o.own => p.own - o.own + (p.kids.saturating_sub(o.kids)).saturating_sub(*gone.get(pid).unwrap_or(&0)), _ if turn == 0 => 0, _ => { names.remove(pid); p.own + p.kids } };
            // A program can change its name just after its start
            if turn % 5 == 0 { names.remove(pid); } let (uid, name) = names.entry(*pid).or_insert_with(|| who(*pid)).clone();
            if always.contains(&uid) { own += used } if used > 0 || always.contains(&uid) { parts.push(format!("{pid}:{uid}:{}:{used}:{}:{name}", p.ppid, p.rss * page)) }
        }
        let b = "/sys/class/power_supply/battery/"; let heat = number(&format!("{b}temp"));
        writeln!(out, "{up:.2}\t{busy}\t{all}\t{}\t{}\t{}\t{}\t{heat}\t{}", mem("MemAvailable:"), mem("SwapFree:"), number(&format!("{b}current_now")), number(&format!("{b}voltage_now")), parts.join("|"))?;
        if turn > 0 { writeln!(live, "{up:.1}\t{:.1}\t{}\t{own}\t{}", (busy - before.0) as f64 * 100.0 / (all - before.1).max(1) as f64, mem("MemAvailable:") / 1024, heat)? }
        before = (busy, all); old = now; turn += 1;
        if Path::new(stop).exists() || secs > 0.0 && t0.elapsed().as_secs_f64() >= secs { return Ok(()) }
        let next = t0 + Duration::from_secs(turn as u64); let n = Instant::now(); if next > n { thread::sleep(next - n) }
    }
}
fn main() {
    let a: Vec<String> = env::args().collect(); let g = |i: usize| a.get(i).map_or("", |s| s.as_str()); let f = |i: usize| g(i).parse::<f64>().unwrap_or(0.0); let token = env::var("BENCH_TOKEN").unwrap_or_default();
    let r = match g(1) { "sample" => sample(g(2), f(3), g(4), g(5)), "hit" => hit(g(2), g(3), f(4) as usize, &token), "stream" => { stream(g(2), g(3), f(4) as usize, f(5), f(6), &token); Ok(()) } "serve" => serve(g(2), f(3) as u64), "get" => get(g(2), f(3), f(4) as usize), _ => Err(bad("see the top of tool.rs")) };
    if let Err(e) = r { eprintln!("{e}"); std::process::exit(1) }
}
