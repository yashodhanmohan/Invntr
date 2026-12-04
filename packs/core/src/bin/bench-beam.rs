#![forbid(unsafe_code)]

use bench_core_instruments::solve_linear;
use bench_protocol::{Request, done, fail, out};
use serde_json::{Value, json};

fn main() {
    let req = Request::read();
    let support = req.str("support").unwrap_or("cantilever");
    let load = req.str("load").unwrap_or("point_end");
    let l = req.f64("length").unwrap_or(1.0);
    let e_mod = req.f64("E").unwrap_or(200e9);
    let i_mom = req.f64("I").unwrap_or(1e-6);
    let p_load = req.f64("P").unwrap_or(1000.0);
    let w_load = req.f64("w").unwrap_or(0.0);
    let n = req.inputs.get("elements").and_then(Value::as_u64).unwrap_or(20) as usize;

    if load == "point_end" && support == "simply_supported" {
        fail(
            "a point load at the end of a simply supported beam sits on a support and bends nothing",
            Some("use load \"point_mid\" or \"udl\", or support \"cantilever\""),
        );
    }
    if load == "point_mid" && n % 2 != 0 {
        fail(
            &format!("point_mid needs an even number of elements so a node sits at mid-span, got {n}"),
            Some(&format!("use elements={}", n + 1)),
        );
    }

    let ei = e_mod * i_mom;
    let h = l / n as f64;
    let ndof = 2 * (n + 1);
    let mut k = vec![vec![0.0; ndof]; ndof];
    let mut f = vec![0.0; ndof];
    let c = ei / h.powi(3);
    let ke = [
        [12.0 * c, 6.0 * h * c, -12.0 * c, 6.0 * h * c],
        [6.0 * h * c, 4.0 * h * h * c, -6.0 * h * c, 2.0 * h * h * c],
        [-12.0 * c, -6.0 * h * c, 12.0 * c, -6.0 * h * c],
        [6.0 * h * c, 2.0 * h * h * c, -6.0 * h * c, 4.0 * h * h * c],
    ];
    let fe = if load == "udl" {
        [w_load * h / 2.0, w_load * h * h / 12.0, w_load * h / 2.0, -w_load * h * h / 12.0]
    } else {
        [0.0; 4]
    };

    for el in 0..n {
        let base = 2 * el;
        for a in 0..4 {
            f[base + a] += fe[a];
            for b in 0..4 {
                k[base + a][base + b] += ke[a][b];
            }
        }
    }
    if load == "point_end" {
        f[2 * n] += p_load;
    } else if load == "point_mid" {
        f[2 * (n / 2)] += p_load;
    }

    let fixed: [usize; 2] = if support == "cantilever" { [0, 1] } else { [0, 2 * n] };
    let free: Vec<usize> = (0..ndof).filter(|d| !fixed.contains(d)).collect();
    let nf = free.len();
    let mut kf = vec![vec![0.0; nf]; nf];
    let mut ff = vec![0.0; nf];
    for (ri, &r) in free.iter().enumerate() {
        ff[ri] = f[r];
        for (ci, &col) in free.iter().enumerate() {
            kf[ri][ci] = k[r][col];
        }
    }
    let uf = solve_linear(kf, ff).unwrap_or_else(|e| fail(&e, None));
    let mut u = vec![0.0; ndof];
    for (idx, &d) in free.iter().enumerate() {
        u[d] = uf[idx];
    }

    let mut m_vec = vec![0.0; n + 1];
    for el in 0..n {
        let base = 2 * el;
        let mut fel = [0.0; 4];
        for a in 0..4 {
            let mut s = 0.0;
            for b in 0..4 {
                s += ke[a][b] * u[base + b];
            }
            fel[a] = s - fe[a];
        }
        if el == 0 {
            m_vec[0] = -fel[1];
        }
        m_vec[el + 1] = fel[3];
    }

    let mut csv = String::from("x_m,deflection_m\n");
    let mut max_defl = 0.0_f64;
    for i in 0..=n {
        let xi = l * i as f64 / n as f64;
        let di = u[2 * i];
        max_defl = max_defl.max(di.abs());
        csv.push_str(&format!("{xi:.6},{di:.9e}\n"));
    }
    let _ = std::fs::write(out("deflection.csv"), csv);
    let max_m = m_vec.iter().map(|v| v.abs()).fold(0.0_f64, f64::max);

    done(json!({
        "max_deflection": max_defl,
        "max_moment": max_m,
    }));
}
