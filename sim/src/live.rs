// SPDX-License-Identifier: Apache-2.0
//! The simulator for a page that somebody plays with. The page calls `frame`
//! again and again and gets what it has to draw, as JSON.
use crate::{
    devices::Kind,
    json::{self, quote},
    load,
    sim::{Event, Sim},
};
use std::fmt::Write;

pub struct Live {
    sim: Sim,
    /// Current of each LED when the last frame ended.
    amps: Vec<f64>,
    said: usize,
    told: usize,
    hz: f64,
    looks: Vec<usize>,
}
impl Live {
    pub fn new(net: &str, firmware: &[u8]) -> Result<Self, String> {
        let mut sim = Sim::new(&json::parse(net)?, load::read(firmware)?)?;
        sim.quiet = true;
        // What the board sends, if it names the net as usual.
        let talks = sim.net("RX").is_ok().then_some("RX");
        if sim.net("TX").is_ok() {
            sim.attach("TX", talks, 115_200)?
        }
        Ok(Self {
            amps: vec![0.0; sim.led_names().len()],
            looks: vec![0; sim.slaves.len()],
            sim,
            said: 0,
            told: 0,
            hz: 0.0,
        })
    }
    pub fn press(&mut self, i: usize, down: bool) {
        if let Some(b) = self.sim.buttons.get(i) {
            let name = b.name.clone();
            // The name is one of its own.
            let _ = self.sim.press(&name, down);
        }
    }
    pub fn set(&mut self, i: usize, what: &str, v: f64) {
        if let Some(s) = self.sim.slaves.get(i) {
            let name = s.name.clone();
            let _ = self.sim.set(&name, what, v);
        }
    }
    /// Run on for some microseconds. LEDs are given as their average current
    /// in mA over that time.
    pub fn frame(&mut self, us: u32) -> String {
        let from = self.sim.now;
        self.sim.run(from + u64::from(us) * 1000);
        let end = self.sim.now;
        let mut since = vec![from; self.amps.len()];
        let mut sum = vec![0.0; self.amps.len()];
        for (t, e) in std::mem::take(&mut self.sim.log) {
            match e {
                Event::Led(i, a) => {
                    let t = t.max(from);
                    sum[i] += self.amps[i] * (t - since[i]) as f64;
                    (since[i], self.amps[i]) = (t, a)
                }
                Event::Tone(hz) => self.hz = hz,
                _ => {}
            }
        }
        self.sim.trace.clear();
        let span = (end - from).max(1) as f64;
        let leds: Vec<String> = (0..sum.len())
            .map(|i| {
                let rest = self.amps[i] * (end - since[i]) as f64;
                format!("{:.4}", ((sum[i] + rest) / span * 1e3).max(0.0))
            })
            .collect();
        let volts: Vec<String> = self.sim.volts.iter().map(|v| format!("{v:.2}")).collect();
        let text = self.sim.text().unwrap_or_default();
        let new: String = text.chars().skip(self.said).collect();
        self.said += new.chars().count();
        let mut screens = vec![];
        for (k, s) in self.sim.slaves.iter_mut().enumerate() {
            if let Kind::Screen(d) = &mut s.kind {
                let changed = !d.log.is_empty() || d.looks.len() != self.looks[k];
                d.log.clear();
                self.looks[k] = d.looks.len();
                if !changed {
                    screens.push("null".to_string());
                    continue;
                }
                let mut bits = String::with_capacity(2048);
                for y in 0..64 {
                    for x in (0..128).step_by(4) {
                        let v = (0..4).fold(0, |v, i| v << 1 | u8::from(d.pixel(x + i, y)));
                        write!(bits, "{v:x}").unwrap()
                    }
                }
                screens.push(quote(&bits))
            }
        }
        let mut problems = vec![];
        if self.sim.problems.len() != self.told {
            self.told = self.sim.problems.len();
            problems = self.sim.problems.keys().map(|p| quote(p)).collect()
        }
        format!(
            "{{\"now\":{:.3},\"volts\":[{}],\"leds\":[{}],\"hz\":{:.1},\"text\":{},\"screens\":[{}],\"problems\":[{}]}}",
            end as f64 / 1e6,
            volts.join(","),
            leds.join(","),
            self.hz,
            quote(&new),
            screens.join(","),
            problems.join(",")
        )
    }
}

/// The page that plays, with all that it needs in one file.
pub fn page(
    net: &str,
    firmware: &[u8],
    svg: &str,
    wasm: &[u8],
    order: &str,
) -> Result<String, String> {
    let sim = Sim::new(&json::parse(net)?, load::read(firmware)?)?;
    let leds: Vec<_> = sim
        .led_names()
        .iter()
        .zip(&sim.spots)
        .map(|(n, (p, c))| format!("[{},{:.3},{:.3},\"{c}\"]", quote(n), p.x, p.y))
        .collect();
    let buttons: Vec<_> = sim
        .buttons
        .iter()
        .map(|b| {
            format!(
                "[{},{:.3},{:.3},{:.3}]",
                quote(&b.name),
                b.place.x,
                b.place.y,
                b.place.w
            )
        })
        .collect();
    let (mut screens, mut sensors) = (vec![], vec![]);
    for (i, s) in sim.slaves.iter().enumerate() {
        let p = s.place;
        match &s.kind {
            Kind::Screen(_) => screens.push(format!(
                "[{:.3},{:.3},{:.3},{:.3},{}]",
                p.x, p.y, p.w, p.h, p.turn
            )),
            Kind::Sensor(d) => sensors.push(format!(
                "[{i},{},{},{}]",
                quote(&s.name),
                d.temperature,
                d.humidity
            )),
        }
    }
    let board = json::parse(net)?;
    let data = format!(
        "{{\"board\":{},\"net\":{},\"firmware\":\"{}\",\"wasm\":\"{}\",\"leds\":[{}],\"buttons\":[{}],\"screens\":[{}],\"sensors\":[{}],\"buzzers\":{}}}",
        quote(board.get("board").text().unwrap_or("Board")),
        quote(net),
        base64(firmware),
        base64(wasm),
        leds.join(","),
        buttons.join(","),
        screens.join(","),
        sensors.join(","),
        sim.buzzers.len()
    );
    Ok(include_str!("live.html")
        .replacen("<!--BOARD-->", svg, 1)
        .replacen("<!--ORDER-->", order, 1)
        .replacen("/*DATA*/null", &data, 1))
}
fn base64(b: &[u8]) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut o = String::new();
    for c in b.chunks(3) {
        let n = c.iter().fold(0u32, |n, x| n << 8 | u32::from(*x)) << (8 * (3 - c.len()));
        for i in 0..4 {
            o.push(if i <= c.len() {
                char::from(T[(n >> (18 - 6 * i) & 63) as usize])
            } else {
                '='
            })
        }
    }
    o
}

/// What the page calls. It writes into memory from `space` and reads the
/// answer at `answer`, whose length is what each call returns.
#[cfg(target_arch = "wasm32")]
mod door {
    use super::Live;
    use std::cell::RefCell;

    thread_local! {
        static LIVE: RefCell<Option<Live>> = const { RefCell::new(None) };
        static SPACE: RefCell<Vec<u8>> = const { RefCell::new(vec![]) };
        static ANSWER: RefCell<String> = const { RefCell::new(String::new()) };
    }
    fn say(s: String) -> usize {
        let n = s.len();
        ANSWER.with(|a| *a.borrow_mut() = s);
        n
    }
    #[no_mangle]
    extern "C" fn space(len: usize) -> *mut u8 {
        SPACE.with(|s| {
            let mut s = s.borrow_mut();
            *s = vec![0; len];
            s.as_mut_ptr()
        })
    }
    #[no_mangle]
    extern "C" fn answer() -> *const u8 {
        ANSWER.with(|a| a.borrow().as_ptr())
    }
    /// The netlist and then the firmware are in `space`. Zero if all is well.
    #[no_mangle]
    extern "C" fn start(net: usize) -> usize {
        let made = SPACE.with(|s| {
            let s = s.borrow();
            let text = std::str::from_utf8(&s[..net]).map_err(|_| "not text".to_string())?;
            Live::new(text, &s[net..])
        });
        match made {
            Ok(l) => {
                LIVE.with(|v| *v.borrow_mut() = Some(l));
                0
            }
            Err(e) => say(e),
        }
    }
    fn with(f: impl FnOnce(&mut Live)) {
        LIVE.with(|l| l.borrow_mut().as_mut().map(f));
    }
    #[no_mangle]
    extern "C" fn frame(us: u32) -> usize {
        let mut n = 0;
        with(|l| n = say(l.frame(us)));
        n
    }
    #[no_mangle]
    extern "C" fn press(i: usize, down: u32) {
        with(|l| l.press(i, down != 0))
    }
    #[no_mangle]
    extern "C" fn set(i: usize, humidity: u32, v: f64) {
        let what = if humidity != 0 {
            "humidity"
        } else {
            "temperature"
        };
        with(|l| l.set(i, what, v))
    }
}

#[test]
fn encodes() {
    for (a, b) in [
        ("", ""),
        ("f", "Zg=="),
        ("fo", "Zm8="),
        ("foo", "Zm9v"),
        ("foob", "Zm9vYg=="),
    ] {
        assert_eq!(base64(a.as_bytes()), b)
    }
}
