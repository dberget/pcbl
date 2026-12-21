// SPDX-License-Identifier: Apache-2.0
//! A page that plays the run again: board, serial text and signals.
use crate::{
    json::quote,
    sim::{Event, Sim},
};

pub fn write(sim: &Sim, svg: &str) -> String {
    let names: Vec<_> = sim.names.iter().map(|n| quote(n)).collect();
    // Times in microseconds, voltages in hundredths.
    let trace: Vec<_> = sim
        .trace
        .iter()
        .map(|&(t, n, v)| format!("{:.1},{n},{:.0}", t as f64 / 1e3, v * 100.0))
        .collect();
    let mut text = vec![];
    let mut lit = vec![];
    for (t, e) in &sim.log {
        let t = *t as f64 / 1e3;
        match e {
            Event::Text(s) => text.push(format!("[{t:.1},{}]", quote(s))),
            Event::Led(i, a) => lit.push(format!("[{t:.1},{i},{:.3}]", a * 1e3)),
        }
    }
    let leds: Vec<_> = sim
        .led_names()
        .iter()
        .zip(&sim.spots)
        .map(|(n, (x, y))| format!("[{},{x:.3},{y:.3}]", quote(n)))
        .collect();
    let data = format!(
        "{{end:{:.1},names:[{}],trace:[{}],text:[{}],lit:[{}],leds:[{}]}}",
        sim.now as f64 / 1e3,
        names.join(","),
        trace.join(","),
        text.join(","),
        lit.join(","),
        leds.join(",")
    );
    include_str!("page.html")
        .replacen("<!--BOARD-->", svg, 1)
        .replacen("/*DATA*/null", &data, 1)
}
