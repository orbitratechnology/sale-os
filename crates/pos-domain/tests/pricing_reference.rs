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
//! - A deal takes its items at their dearest, each item once, and of all the ways to use the deals
//!   the one that saves most. What it saves is shared by what the items cost; free items are the
//!   cheapest of theirs. It is a line discount.
//! - Service on the sum of the nets, then the levy on that with the service: rounded once each,
//!   shared like the order discount, and part of the line's net from there on.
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

/// One item that a deal can take: its line, product and price.
type Item = (usize, String, i128);

/// What the deals take off each line, and the name it goes by.
fn deals(sc: &Value) -> Vec<(i128, String)> {
    let lines = sc["lines"].as_array().unwrap();
    let mut items: Vec<Item> = vec![];
    for (i, l) in lines.iter().enumerate() {
        let set = l["priceSet"] == true || l.get("labelGross").is_some() || l.get("discount").is_some();
        let (n, d) = fraction(&l["quantity"]);
        for _ in 0..if set { 0 } else { n / d } {
            let product = l.get("product").unwrap_or(&l["id"]);
            items.push((i, product.as_str().unwrap().to_owned(), int(&l["unitPrice"])));
        }
    }
    items.sort_by_key(|i| (-i.2, i.0));
    let none = vec![(0, String::new()); lines.len()];
    let Some(all) = sc["deals"].as_array() else {
        return none;
    };
    most(&items, all, none)
}

/// Every way to use the deals one after another; the one that saves most.
fn most(items: &[Item], deals: &[Value], off: Vec<(i128, String)>) -> Vec<(i128, String)> {
    let saved = |off: &[(i128, String)]| off.iter().map(|o| o.0).sum::<i128>();
    let mut best = off.clone();
    for deal in deals {
        let Some((taken, less)) = once(items, deal) else {
            continue;
        };
        let mut next = off.clone();
        for (at, less) in taken.iter().zip(less).filter(|(_, less)| *less > 0) {
            let line = &mut next[items[*at].0];
            line.0 += less;
            let name = deal["name"].as_str().unwrap();
            if !line.1.contains(name) {
                line.1 = [line.1.as_str(), name].join(if line.1.is_empty() { "" } else { " + " });
            }
        }
        let mut left = items.to_vec();
        for at in taken.iter().rev() {
            left.remove(*at);
        }
        let next = most(&left, deals, next);
        if saved(&next) > saved(&best) {
            best = next;
        }
    }
    best
}

/// The items one use takes, in order, and what it saves on each.
fn once(items: &[Item], deal: &Value) -> Option<(Vec<usize>, Vec<i128>)> {
    let of: Vec<(&str, usize)> = deal["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| {
            (
                i["product"].as_str().unwrap(),
                i["quantity"].as_u64().unwrap_or(1) as usize,
            )
        })
        .collect();
    let find = |n: usize, of: &[&str]| -> Option<Vec<usize>> {
        let at: Vec<usize> = (0..items.len())
            .filter(|i| of.contains(&items[*i].1.as_str()))
            .take(n)
            .collect();
        (at.len() == n).then_some(at)
    };
    let any: Vec<&str> = of.iter().map(|o| o.0).collect();
    if let Some(free) = deal["free"].as_u64() {
        let taken = find((deal["buy"].as_u64().unwrap() + free) as usize, &any)?;
        let paid = taken.len() - free as usize;
        let less = taken
            .iter()
            .enumerate()
            .map(|(i, at)| if i < paid { 0 } else { items[*at].2 })
            .collect();
        return Some((taken, less));
    }
    let taken = match deal["quantity"].as_u64() {
        Some(n) => find(n as usize, &any)?,
        None => {
            let mut all = vec![];
            for (product, n) in of {
                all.extend(find(n, &[product])?);
            }
            all.sort_unstable();
            all
        }
    };
    // Shared between the lines, then between a line's own items.
    let costs: Vec<i128> = taken.iter().map(|at| items[*at].2).collect();
    let save = costs.iter().sum::<i128>() - int(&deal["price"]);
    if save <= 0 {
        return None;
    }
    let mut lines: Vec<(usize, i128)> = vec![];
    for (at, cost) in taken.iter().zip(&costs) {
        match lines.iter_mut().find(|l| l.0 == items[*at].0) {
            Some(l) => l.1 += cost,
            None => lines.push((items[*at].0, *cost)),
        }
    }
    let parts = share(save, &lines.iter().map(|l| l.1).collect::<Vec<_>>());
    let mut less = vec![0; taken.len()];
    for ((line, _), part) in lines.iter().zip(parts) {
        less[taken.iter().position(|at| items[*at].0 == *line).unwrap()] = part;
    }
    Some((taken, less))
}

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

    let deals = deals(sc);
    let (mut gross, mut off, mut net) = (vec![], vec![], vec![]);
    for (l, (less, _)) in lines.iter().zip(&deals) {
        let (n, d) = fraction(&l["quantity"]);
        let price = int(&l["unitPrice"]);
        if n <= 0 || price < 0 {
            return Err("VALIDATION_FAILED");
        }
        let g = l.get("labelGross").map_or_else(|| round(price * n, d, even), int);
        let o = discount(g, &l["discount"], even) + less;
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
    let mut net: Vec<i128> = net.iter().zip(&shares).map(|(net, off)| net - off).collect();
    let mut charges = vec![];
    for of in ["serviceChargePpm", "levyPpm"] {
        let whole = sc
            .get(of)
            .map_or(0, |ppm| round(net.iter().sum::<i128>() * int(ppm), PPM, even));
        let parts = share(whole, &net);
        net = net.iter().zip(&parts).map(|(net, part)| net + part).collect();
        charges.push((whole, parts));
    }

    let (mut out, mut per_rate) = (vec![], Vec::<(Value, i128, i128)>::new());
    let (mut taxes, mut total) = (0, 0);
    for (i, l) in lines.iter().enumerate() {
        let net = net[i];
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
        let mut line = json!({
            "id": l["id"], "gross": amount(gross[i]), "lineDiscount": amount(off[i]),
            "orderDiscount": amount(shares[i]), "taxLines": tax_lines, "tax": amount(tax),
            "total": amount(paid),
        });
        if sc.get("deals").is_some() {
            line["deal"] = Some(&deals[i].1).filter(|name| !name.is_empty()).cloned().into();
        }
        if sc.get("serviceChargePpm").or(sc.get("levyPpm")).is_some() {
            line["serviceCharge"] = amount(charges[0].1[i]);
            line["levy"] = amount(charges[1].1[i]);
        }
        out.push(line);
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
    if sc.get("serviceChargePpm").or(sc.get("levyPpm")).is_some() {
        expect["serviceChargeTotal"] = amount(charges[0].0);
        expect["levyTotal"] = amount(charges[1].0);
    }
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
    assert!(seen >= 68, "only {seen} scenarios");
    assert!(
        wrong.is_empty(),
        "{} scenarios differ:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}
