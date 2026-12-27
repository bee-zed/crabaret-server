// Times requests to a media server over one kept connection, like an app does. Also many viewers at once.
// usage: hit <host:port> <file with "name<TAB>method<TAB>path<TAB>body"> <times each> [token]     prints name, ok, bytes, p50, p95, max (ms)
//        hit <host:port> stream <path> <viewers> <seconds> <bytes a second for each, 0 = as fast as possible> [token]
use std::{env, fs, io::{BufRead, BufReader, Read, Write}, net::TcpStream, thread, time::{Duration, Instant}};
struct C { r: BufReader<TcpStream>, host: String, auth: String }
impl C {
    fn new(host: &str, token: &str) -> C { let s = TcpStream::connect(host).expect("connect"); s.set_nodelay(true).unwrap(); s.set_read_timeout(Some(Duration::from_secs(30))).unwrap(); C { r: BufReader::with_capacity(1 << 16, s), host: host.into(), auth: format!("Authorization: MediaBrowser Client=\"Bench\", Device=\"Bench\", DeviceId=\"bench\", Version=\"1\", Token=\"{token}\"\r\n") } }
    fn send(&mut self, m: &str, p: &str, extra: &str, body: &str) { let t = if body.is_empty() { String::new() } else { "Content-Type: application/json\r\n".into() }; let q = format!("{m} {p} HTTP/1.1\r\nHost: {}\r\nAccept: */*\r\n{}{extra}{t}Content-Length: {}\r\n\r\n{body}", self.host, self.auth, body.len()); self.r.get_mut().write_all(q.as_bytes()).unwrap() }
    fn line(&mut self) -> String { let mut s = String::new(); self.r.read_line(&mut s).unwrap(); s.trim_end().into() }
    /// status, length or None when it comes in chunks, whether the server closes
    fn head(&mut self) -> (u16, Option<u64>, bool) {
        let s: u16 = self.line().split(' ').nth(1).and_then(|x| x.parse().ok()).unwrap_or(0); let (mut n, mut close) = (Some(0), false);
        loop { let l = self.line().to_ascii_lowercase(); if l.is_empty() { return (s, n, close) } if let Some(x) = l.strip_prefix("content-length:") { n = x.trim().parse().ok() } if l.starts_with("transfer-encoding:") && l.contains("chunked") { n = None } if l.starts_with("connection:") && l.contains("close") { close = true } }
    }
    fn eat(&mut self, mut n: u64) { let mut b = vec![0u8; 1 << 16]; while n > 0 { let m = (n as usize).min(b.len()); let k = self.r.read(&mut b[..m]).unwrap(); assert!(k > 0, "cut off"); n -= k as u64 } }
    fn body(&mut self, n: Option<u64>) -> u64 { if let Some(n) = n { self.eat(n); return n } let mut t = 0; loop { let k = u64::from_str_radix(self.line().split(';').next().unwrap(), 16).unwrap(); if k == 0 { while !self.line().is_empty() {} return t } self.eat(k); self.line(); t += k } }
}
fn main() {
    let a: Vec<String> = env::args().collect(); let host = a[1].clone();
    if a[2] == "stream" {
        let (path, n, secs, rate) = (a[3].clone(), a[4].parse::<usize>().unwrap(), a[5].parse::<f64>().unwrap(), a[6].parse::<f64>().unwrap()); let token = a.get(7).cloned().unwrap_or_default();
        let t: Vec<_> = (0..n).map(|k| { let (host, path, token) = (host.clone(), path.clone(), token.clone()); thread::spawn(move || {
            let mut c = C::new(&host, &token); let t0 = Instant::now(); let (mut got, mut first, mut late) = (0u64, 0.0, 0.0f64); let mut b = vec![0u8; 1 << 16];
            while t0.elapsed().as_secs_f64() < secs { c.send("GET", &path, "Range: bytes=0-\r\n", ""); let (s, len, close) = c.head(); assert!(s == 206 || s == 200, "status {}", s); if first == 0.0 { first = t0.elapsed().as_secs_f64() * 1e3 } let mut left = len.expect("length");
                while left > 0 && t0.elapsed().as_secs_f64() < secs { let k = c.r.read(&mut b).unwrap(); assert!(k > 0); left -= k as u64; got += k as u64; if rate > 0.0 { let due = got as f64 / rate - t0.elapsed().as_secs_f64(); if due > 0.0 { thread::sleep(Duration::from_secs_f64(due)) } else { late = late.max(-due) } } }
                if left > 0 { break } if close { c = C::new(&host, &token) } }
            let _ = k; (got, first, late, t0.elapsed().as_secs_f64()) }) }).collect();
        let r: Vec<_> = t.into_iter().map(|t| t.join().unwrap()).collect();
        println!("viewers {n}\tMB/s {:.1}\tslowest first byte ms {:.1}\tmost behind s {:.2}\tbytes {}", r.iter().map(|x| x.0 as f64 / x.3).sum::<f64>() / 1e6, r.iter().map(|x| x.1).fold(0.0, f64::max), r.iter().map(|x| x.2).fold(0.0, f64::max), r.iter().map(|x| x.0).sum::<u64>());
        return;
    }
    let times: usize = a[3].parse().unwrap(); let token = a.get(4).cloned().unwrap_or_default(); let mut c = C::new(&host, &token);
    for l in fs::read_to_string(&a[2]).unwrap().lines() {
        let f: Vec<&str> = l.split('\t').collect(); let (mut ms, mut ok, mut size, mut st) = (vec![], 0, 0, 0);
        for i in 0..times + 3 { let t = Instant::now(); c.send(f[1], f[2], "", f.get(3).unwrap_or(&"")); let (s, n, close) = c.head(); size = c.body(n); let e = t.elapsed().as_secs_f64() * 1e3; st = s; if close { c = C::new(&host, &token) } if i >= 3 { ms.push(e); if (200..300).contains(&s) { ok += 1 } } }
        ms.sort_by(f64::total_cmp); println!("{}\t{ok}/{times}\t{st}\t{size}\t{:.2}\t{:.2}\t{:.2}", f[0], ms[times / 2], ms[(times * 95 / 100).min(times - 1)], ms[times - 1]);
    }
}
