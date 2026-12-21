// SPDX-License-Identifier: Apache-2.0
//! A page that plays the run again: board, serial text and signals.
use crate::{
    devices::Kind,
    json::quote,
    sim::{Event, Sim},
};

/// `order` is the button that pcbl put into board.html, if it is there.
pub fn write(sim: &Sim, svg: &str, order: &str) -> String {
    let names: Vec<_> = sim.names.iter().map(|n| quote(n)).collect();
    // Times in microseconds, voltages in hundredths.
    let trace: Vec<_> = sim
        .trace
        .iter()
        .map(|&(t, n, v)| format!("{:.1},{n},{:.0}", t as f64 / 1e3, v * 100.0))
        .collect();
    let mut text = vec![];
    let mut lit = vec![];
    let mut presses = vec![];
    let mut tones = vec![];
    for (t, e) in &sim.log {
        let t = *t as f64 / 1e3;
        match e {
            Event::Text(s) => text.push(format!("[{t:.1},{}]", quote(s))),
            Event::Led(i, a) => lit.push(format!("[{t:.1},{i},{:.3}]", a * 1e3)),
            Event::Press(i, d) => presses.push(format!("[{t:.1},{i},{}]", u8::from(*d))),
            Event::Tone(hz) => tones.push(format!("[{t:.1},{hz:.1}]")),
        }
    }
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
    let mut screens = vec![];
    for s in &sim.slaves {
        if let Kind::Screen(d) = &s.kind {
            let p = s.place;
            let log: Vec<_> = d
                .log
                .iter()
                .map(|(t, i, v)| format!("{:.0},{i},{v}", *t as f64 / 1e3))
                .collect();
            let looks: Vec<_> = d
                .looks
                .iter()
                .map(|(t, l)| {
                    let l: Vec<_> = l.iter().map(|b| u8::from(*b).to_string()).collect();
                    format!("[{:.1},{}]", *t as f64 / 1e3, l.join(","))
                })
                .collect();
            screens.push(format!(
                "{{x:{:.3},y:{:.3},w:{:.3},h:{:.3},turn:{},log:[{}],looks:[{}]}}",
                p.x,
                p.y,
                p.w,
                p.h,
                p.turn,
                log.join(","),
                looks.join(",")
            ))
        }
    }
    let data = format!(
        "{{end:{:.1},names:[{}],trace:[{}],text:[{}],lit:[{}],leds:[{}],presses:[{}],buttons:[{}],tones:[{}],buzzers:{},screens:[{}]}}",
        sim.now as f64 / 1e3,
        names.join(","),
        trace.join(","),
        text.join(","),
        lit.join(","),
        leds.join(","),
        presses.join(","),
        buttons.join(","),
        tones.join(","),
        sim.buzzers.len(),
        screens.join(",")
    );
    include_str!("page.html")
        .replacen("<!--BOARD-->", svg, 1)
        .replacen("/*DATA*/null", &data, 1)
        .replacen("<!--ORDER-->", order, 1)
}
