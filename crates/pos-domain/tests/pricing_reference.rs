//! E08-T03: where the expected values of `tests/fixtures/pricing/*.json` come from.
//!
//! This is a second, independent reading of ADR-004. It works in exact fractions of `i128`,
//! straight from the rules in `docs/adr/0004-rounding-policy-*.md`, and uses nothing of
//! `pos_domain`; `pricing_goldens.rs` then holds the real pricing code to the same files.
//!
//! - Round half away from zero (or half to even when a scenario says so), once per step.
//! - Gross = round(unit price × quantity), or the label's price.
//! - A line discount is on the rounded gross. The order discount is shared pro rata by the nets
//!   before it: largest remainder, ties to the first line.
//! - Tax per line and rate: exclusive round(net × r); inclusive round(net × R / (1 + R)), shared
//!   between the rates by largest remainder.
//! - Totals are sums of rounded lines and never rounded again.
//! - Cash rounding only when every tender is cash, and apart from the lines.
//! - A partial return refunds round(total × returned after / sold) − round(total × returned
//!   before / sold).
//!
//! To add a scenario, write its inputs in the JSON and run this test: it prints the `expect` to
//! review and paste. Changing how money is rounded changes these files in the same pull request
//! (CODEOWNERS).

use serde_json::{Map, Value, json};
use std::path::Path;

const PPM: i128 = 1_000_000;

/// `n / d`, rounded once.
fn round(n: i128, d: i128, even: bool) -> i128 {
    assert!(d > 0);
    let (whole, twice) = (n.abs() / d, 2 * (n.abs() % d));
    let up = twice > d || (twice == d && (!even || whole % 2 == 1));
    n.signum() * (whole + i128::from(up))
}

/// `total` in proportion to `weights`, to the last unit.
fn share(total: i128, weights: &[i128]) -> Vec<i128> {
    let all: i128 = weights.iter().sum();
    if all == 0 {
        return vec![0; weights.len()];
    }
    let mut parts: Vec<_> = weights.iter().map(|w| total * w / all).collect();
    let mut order: Vec<_> = (0..weights.len()).collect();
    // The sort is stable: equal remainders stay in the order of the lines.
    order.sort_by_key(|i| -(total * weights[*i] % all));
    let left = total - parts.iter().sum::<i128>();
    for i in order.into_iter().take(usize::try_from(left).unwrap()) {
        parts[i] += 1;
    }
    parts
}

fn int(v: &Value) -> i128 {
    i128::from(v.as_i64().unwrap_or_else(|| panic!("{v} is not an amount")))
}

/// A decimal text as a fraction: "0.333" is (333, 1000).
fn fraction(v: &Value) -> (i128, i128) {
    let text = v.as_str().unwrap();
    let (whole, part) = text.split_once('.').unwrap_or((text, ""));
    let d = 10_i128.pow(u32::try_from(part.len()).unwrap());
    (format!("{whole}{part}").parse().unwrap(), d)
}

/// "-1,234.56".
fn written(minor: i128, exponent: usize) -> String {
    let digits = format!("{:0>1$}", minor.abs(), exponent + 1);
    let (whole, part) = digits.split_at(digits.len() - exponent);
    let mut out = String::from(if minor < 0 { "-" } else { "" });
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if exponent > 0 {
        out.push('.');
        out.push_str(part);
    }
    out
}

type Refused = &'static str;

fn discount(on: i128, d: &Value, even: bool) -> i128 {
    match (d.get("percentPpm"), d.get("fixed")) {
        (Some(ppm), _) => round(on * int(ppm), PPM, even),
        (_, Some(fixed)) => int(fixed),
        _ => 0,
    }
}

fn cart(sc: &Value) -> Result<Value, Refused> {
    let even = sc["rounding"] == "half_even";
    let lines = sc["lines"].as_array().unwrap();
    let ppm = |rate: &Value| int(&sc["rates"][rate.as_str().unwrap()]["ppm"]);

    let (mut gross, mut off, mut net) = (vec![], vec![], vec![]);
    for l in lines {
        let (n, d) = fraction(&l["quantity"]);
        let price = int(&l["unitPrice"]);
        if n <= 0 || price < 0 {
            return Err("VALIDATION_FAILED");
        }
        let g = l.get("labelGross").map_or_else(|| round(price * n, d, even), int);
        let o = discount(g, &l["discount"], even);
        if o < 0 {
            return Err("VALIDATION_FAILED");
        }
        if o > g {
            return Err("PRICING_DISCOUNT_EXCEEDS");
        }
        gross.push(g);
        off.push(o);
        net.push(g - o);
    }
    let sum: i128 = net.iter().sum();
    let order = discount(sum, &sc["orderDiscount"], even);
    if order < 0 || order > sum {
        return Err("PRICING_DISCOUNT_EXCEEDS");
    }
    let shares = share(order, &net);

    let (mut out, mut per_rate) = (vec![], Vec::<(Value, i128, i128)>::new());
    let (mut taxes, mut total) = (0, 0);
    for (i, l) in lines.iter().enumerate() {
        let net = net[i] - shares[i];
        let rates = l["taxes"].as_array().cloned().unwrap_or_default();
        let parts: Vec<i128> = if sc["taxMode"] == "exclusive" {
            rates.iter().map(|r| round(net * ppm(r), PPM, even)).collect()
        } else {
            let each: Vec<_> = rates.iter().map(ppm).collect();
            let all: i128 = each.iter().sum();
            share(round(net * all, PPM + all, even), &each)
        };
        let tax: i128 = parts.iter().sum();
        let (taxable, paid) = if sc["taxMode"] == "exclusive" {
            (net, net + tax)
        } else {
            (net - tax, net)
        };
        for (rate, tax) in rates.iter().zip(&parts) {
            match per_rate.iter_mut().find(|r| r.0 == *rate) {
                Some(r) => (r.1, r.2) = (r.1 + taxable, r.2 + tax),
                None => per_rate.push((rate.clone(), taxable, *tax)),
            }
        }
        let tax_lines: Vec<_> = rates
            .iter()
            .zip(&parts)
            .map(|(rate, tax)| json!({"rate": rate, "taxable": amount(taxable), "tax": amount(*tax)}))
            .collect();
        out.push(json!({
            "id": l["id"], "gross": amount(gross[i]), "lineDiscount": amount(off[i]),
            "orderDiscount": amount(shares[i]), "taxLines": tax_lines, "tax": amount(tax),
            "total": amount(paid),
        }));
        taxes += tax;
        total += paid;
    }
    let breakdown: Vec<_> = per_rate
        .iter()
        .map(|(rate, taxable, tax)| json!({"rate": rate, "taxable": amount(*taxable), "tax": amount(*tax)}))
        .collect();
    let mut expect = json!({
        "lines": out,
        "subtotal": amount(gross.iter().sum()),
        "lineDiscountTotal": amount(off.iter().sum()),
        "orderDiscountTotal": amount(order),
        "taxTotal": amount(taxes),
        "taxBreakdown": breakdown,
        "total": amount(total),
    });
    if let Some(tenders) = sc["tenders"].as_array() {
        expect["settlement"] = settle(total, tenders, sc, even)?;
    }
    Ok(expect)
}

fn settle(total: i128, tenders: &[Value], sc: &Value, even: bool) -> Result<Value, Refused> {
    let step = sc.get("cashIncrement").map_or(0, int);
    let due = if step > 0 && tenders.iter().all(|t| t["kind"] == "cash") {
        round(total, step, even) * step
    } else {
        total
    };
    let (mut left, mut change) = (due, 0);
    for (i, t) in tenders.iter().enumerate() {
        let given = int(&t["amount"]);
        let taken = given.min(left);
        if t["kind"] == "cash" {
            change = given - taken;
            assert!(
                change == 0 || i + 1 == tenders.len(),
                "only the last cash gives change"
            );
        } else {
            assert_eq!(given, taken, "only cash may be more than what is due");
        }
        left -= taken;
    }
    if left > 0 {
        return Err("TENDER_INSUFFICIENT");
    }
    Ok(json!({"rounding": amount(due - total), "totalDue": amount(due), "change": amount(change)}))
}

fn returns(sc: &Value) -> Value {
    let sold = &sc["sold"];
    let (n, d) = fraction(&sold["quantity"]);
    let mut back = (0, 1);
    let mut out = vec![];
    for r in sc["returns"].as_array().unwrap() {
        let (rn, rd) = fraction(&r["quantity"]);
        let after = (back.0 * rd + rn * back.1, back.1 * rd);
        // What has been given back of `of` once `q` of the line is back.
        let given = |of: &Value, q: (i128, i128)| round(int(of) * q.0 * d, q.1 * n, false);
        let part = |of: &Value| amount(given(of, after) - given(of, back));
        out.push(
            json!({"quantity": r["quantity"], "refund": part(&sold["total"]), "tax": part(&sold["tax"])}),
        );
        back = after;
    }
    assert!(back.0 * d <= n * back.1, "more comes back than was sold");
    json!({ "returns": out })
}

fn amount(minor: i128) -> Value {
    i64::try_from(minor).unwrap().into()
}

/// The same amounts as people read them.
fn display(expect: &Value, exponent: usize) -> Value {
    let show = |v: &Value| Value::from(written(int(v), exponent));
    let each = |of: &str, part: &str| -> Option<Value> {
        Some(expect[of].as_array()?.iter().map(|x| show(&x[part])).collect())
    };
    let mut out = Map::new();
    let single = expect.as_object().unwrap().iter();
    let settled = expect["settlement"].as_object().into_iter().flatten();
    out.extend(
        single
            .chain(settled)
            .filter(|(_, v)| v.is_i64())
            .map(|(k, v)| (k.clone(), show(v))),
    );
    out.extend(each("lines", "total").map(|v| ("lineTotals".to_owned(), v)));
    out.extend(each("returns", "refund").map(|v| ("refunds".to_owned(), v)));
    out.into()
}

#[test]
fn the_goldens_are_what_adr_004_says() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/pricing");
    let (mut seen, mut wrong) = (0, vec![]);
    for file in std::fs::read_dir(dir).unwrap() {
        let doc: Value = serde_json::from_slice(&std::fs::read(file.unwrap().path()).unwrap()).unwrap();
        for sc in doc["scenarios"].as_array().unwrap() {
            seen += 1;
            let exponent = usize::try_from(int(&sc["currency"]["exponent"])).unwrap();
            let (field, right) = match if sc["kind"] == "return" {
                Ok(returns(sc))
            } else {
                cart(sc)
            } {
                Err(code) => ("expectError", code.into()),
                Ok(mut expect) => {
                    expect["display"] = display(&expect, exponent);
                    ("expect", expect)
                }
            };
            if sc.get(field) != Some(&right) {
                let right = serde_json::to_string_pretty(&right).unwrap();
                wrong.push(format!("{}:\n\"{field}\": {right}", sc["id"]));
            }
        }
    }
    assert!(seen >= 58, "only {seen} scenarios");
    assert!(
        wrong.is_empty(),
        "{} scenarios differ:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}
