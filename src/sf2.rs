//! SoundFont 2: RIFF-парсер (phdr/pbag/pgen/inst/ibag/igen/shdr/smpl),
//! регионы пресетов и генератор демо-SF2 (проходит через тот же парсер).

use crate::bank::*;
use crate::util::*;
use std::collections::HashMap;

pub const G_KEYRANGE: u16 = 43;
pub const G_VELRANGE: u16 = 44;
pub const G_INSTR: u16 = 41;
pub const G_ROOT: u16 = 58;
pub const G_COARSE: u16 = 51;
pub const G_FINE: u16 = 52;
pub const G_ATTN: u16 = 48;
pub const G_PAN: u16 = 17;
pub const G_MODES: u16 = 54;
pub const G_SCALE: u16 = 56;
pub const G_EXCL: u16 = 57;
pub const G_SAMPLE: u16 = 53;
pub const G_ATK: u16 = 34;
pub const G_DEC: u16 = 36;
pub const G_SUS: u16 = 37;
pub const G_REL: u16 = 38;
pub const G_OFFS: u16 = 0;
pub const G_OFFLS: u16 = 2;
pub const G_OFFLE: u16 = 3;
pub const G_OFFSC: u16 = 4;
pub const G_OFFLSC: u16 = 45;
pub const G_OFFLEC: u16 = 50;

pub struct Sf2Sample {
    pub name: String,
    pub start: usize,
    pub end: usize,
    pub ls: i64,
    pub le: i64,
    pub rate: u32,
    pub key: u8,
    pub corr: i8,
    pub typ: u16,
}

pub struct PresetHdr {
    pub name: String,
    pub preset: u16,
    pub bank: u16,
    pub bs: usize,
    pub be: usize,
}

pub struct InstHdr {
    pub name: String,
    pub bs: usize,
    pub be: usize,
}

pub struct Sf2Bank {
    pub name: String,
    pub pcm: Vec<i16>,
    pub samples: Vec<Sf2Sample>,
    pub presets: Vec<PresetHdr>,
    pub instruments: Vec<InstHdr>,
    pbag: Vec<usize>,
    pgo: Vec<u16>,
    pga: Vec<i16>,
    ibag: Vec<usize>,
    igo: Vec<u16>,
    iga: Vec<i16>,
}

#[derive(Clone, Debug)]
pub struct Region {
    pub sid: usize,
    pub kl: i32,
    pub kh: i32,
    pub vl: i32,
    pub vh: i32,
    pub root: i32,
    pub coarse: i32,
    pub fine: i32,
    pub gain: f64,
    pub pan: f64,
    pub scale: f64,
    pub excl: u16,
    pub modes: u8,
    pub looped: bool,
    pub off: f64,
    pub ls: f64,
    pub le: f64,
    pub rate: u32,
    pub atk: f64,
    pub dec: f64,
    pub sus: f64,
    pub rel: f64,
}

fn rd16(d: &[u8], o: usize) -> u16 {
    if o + 2 <= d.len() {
        u16::from_le_bytes([d[o], d[o + 1]])
    } else {
        0
    }
}
fn rd32(d: &[u8], o: usize) -> u32 {
    if o + 4 <= d.len() {
        u32::from_le_bytes([d[o], d[o + 1], d[o + 2], d[o + 3]])
    } else {
        0
    }
}
fn rd_str(d: &[u8], o: usize, n: usize) -> String {
    let mut s = String::new();
    for i in 0..n {
        let c = *d.get(o + i).unwrap_or(&0);
        if c == 0 {
            break;
        }
        s.push(c as char);
    }
    s
}

fn tc2s(tc: i32, mn: f64, mx: f64) -> f64 {
    if tc <= -11900 {
        return mn;
    }
    clamp(2f64.powf(tc as f64 / 1200.0), mn, mx)
}

type Gens = HashMap<u16, (i16, u16)>;

fn zone_gens(op: &[u16], am: &[i16], bag: &[usize], bi: usize) -> Gens {
    let mut m = Gens::new();
    if bi + 1 >= bag.len() {
        return m;
    }
    let s = bag[bi];
    let e = bag[bi + 1].min(op.len());
    for i in s..e {
        m.insert(op[i], (am[i], am[i] as u16));
    }
    m
}

fn gn(m: &Gens, k: u16, d: i32) -> i32 {
    m.get(&k).map(|g| g.0 as i32).unwrap_or(d)
}

fn walk(d: &[u8], from: usize, to: usize) -> Vec<([u8; 4], usize, usize)> {
    let mut v = Vec::new();
    let mut o = from;
    while o + 8 <= to {
        let id = [d[o], d[o + 1], d[o + 2], d[o + 3]];
        let mut sz = rd32(d, o + 4) as usize;
        let ds = o + 8;
        if ds + sz > to {
            sz = to.saturating_sub(ds);
        }
        v.push((id, ds, sz));
        o = ds + sz + (sz & 1);
    }
    v
}

impl Sf2Bank {
    pub fn parse(d: &[u8]) -> Result<Sf2Bank, String> {
        if d.len() < 12 || &d[0..4] != b"RIFF" || &d[8..12] != b"sfbk" {
            return Err("RIFF/sfbk expected".into());
        }
        let end = 8usize.checked_add(rd32(d, 4) as usize)
            .ok_or("RIFF size overflow")?;
        if end < 12 || end > d.len() {
            return Err("truncated or invalid RIFF container".into());
        }
        let mut name = String::new();
        let mut sdta: Option<(usize, usize)> = None;
        let mut pdta: HashMap<String, (usize, usize)> = HashMap::new();
        for (id, ds, sz) in walk(d, 12, end) {
            if &id != b"LIST" || sz < 4 {
                continue;
            }
            let ty = [d[ds], d[ds + 1], d[ds + 2], d[ds + 3]];
            for (si, sd, ss) in walk(d, ds + 4, ds + sz) {
                match &ty {
                    b"INFO" if &si == b"INAM" => name = rd_str(d, sd, ss),
                    b"sdta" if &si == b"smpl" && sdta.is_none() => sdta = Some((sd, ss)),
                    b"pdta" => {
                        pdta.insert(String::from_utf8_lossy(&si).to_string(), (sd, ss));
                    }
                    _ => {}
                }
            }
        }
        let need = ["phdr", "pbag", "pgen", "inst", "ibag", "igen", "shdr"];
        let sdta = match sdta {
            Some(s) if need.iter().all(|k| pdta.contains_key(*k)) => s,
            _ => return Err("pdta/sdta missing".into()),
        };
        // Hydra tables consist of fixed-size records and require terminal records.
        for (key, size) in [("phdr", 38), ("pbag", 4), ("pgen", 4),
                            ("inst", 22), ("ibag", 4), ("igen", 4), ("shdr", 46)] {
            let len = pdta[key].1;
            if len < size || len % size != 0 {
                return Err(format!("invalid {} table size", key));
            }
        }
        if sdta.1 % 2 != 0 {
            return Err("invalid 16-bit sample data size".into());
        }
        let bl = (sdta.1 & !1).min(d.len().saturating_sub(sdta.0));
        let pcm: Vec<i16> = d[sdta.0..sdta.0 + bl].chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
        let rec = |k: &str, sz: usize| -> (usize, usize) {
            let c = pdta[k];
            (c.0, (c.1 / sz).min(d.len().saturating_sub(c.0) / sz))
        };

        let (so, sn) = rec("shdr", 46);
        let mut samples = Vec::new();
        // The final shdr record is a terminal marker, not a sample.
        for i in 0..sn.saturating_sub(1) {
            let o = so + i * 46;
            let st = rd32(d, o + 20) as i64;
            let en = rd32(d, o + 24) as i64;
            if st >= en || en > pcm.len() as i64 {
                return Err(format!("invalid sample bounds in shdr record {}", i));
            }
            samples.push(Sf2Sample {
                name: rd_str(d, o, 20),
                start: st as usize,
                end: en as usize,
                ls: rd32(d, o + 28) as i64,
                le: rd32(d, o + 32) as i64,
                rate: match rd32(d, o + 36) {
                    0 => 44100,
                    r => r,
                },
                key: d[o + 40],
                corr: d[o + 41] as i8,
                typ: rd16(d, o + 44),
            });
        }

        let (po, pn) = rec("phdr", 38);
        let pr: Vec<(String, u16, u16, usize)> = (0..pn)
            .map(|i| {
                let o = po + i * 38;
                (rd_str(d, o, 20), rd16(d, o + 20), rd16(d, o + 22), rd16(d, o + 24) as usize)
            })
            .collect();
        let presets: Vec<PresetHdr> = (0..pr.len().saturating_sub(1))
            .map(|i| PresetHdr { name: pr[i].0.clone(), preset: pr[i].1, bank: pr[i].2, bs: pr[i].3, be: pr[i + 1].3 })
            .collect();

        let (io, inn) = rec("inst", 22);
        let ir: Vec<(String, usize)> = (0..inn)
            .map(|i| {
                let o = io + i * 22;
                (rd_str(d, o, 20), rd16(d, o + 20) as usize)
            })
            .collect();
        let instruments: Vec<InstHdr> = (0..ir.len().saturating_sub(1))
            .map(|i| InstHdr { name: ir[i].0.clone(), bs: ir[i].1, be: ir[i + 1].1 })
            .collect();

        let bags = |k: &str| -> Vec<usize> {
            let (o, n) = rec(k, 4);
            (0..n).map(|j| rd16(d, o + j * 4) as usize).collect()
        };
        let gens = |k: &str| -> (Vec<u16>, Vec<i16>) {
            let (o, n) = rec(k, 4);
            let op = (0..n).map(|j| rd16(d, o + j * 4)).collect();
            let am = (0..n).map(|j| rd16(d, o + j * 4 + 2) as i16).collect();
            (op, am)
        };
        let (pgo, pga) = gens("pgen");
        let (igo, iga) = gens("igen");
        // Reject malformed indices here rather than panicking later in regions().
        let valid_bags = |bags: &[usize], gens: usize| {
            !bags.is_empty() && bags.windows(2).all(|w| w[0] <= w[1])
                && bags.iter().all(|&i| i <= gens)
        };
        let valid_zones = |ranges: &[(usize, usize)], bags: usize| {
            ranges.iter().all(|&(start, end)| start <= end && end < bags)
        };
        let pb = bags("pbag");
        let ib = bags("ibag");
        if !valid_bags(&pb, pgo.len()) || !valid_bags(&ib, igo.len())
            || !valid_zones(&presets.iter().map(|p| (p.bs, p.be)).collect::<Vec<_>>(), pb.len())
            || !valid_zones(&instruments.iter().map(|i| (i.bs, i.be)).collect::<Vec<_>>(), ib.len()) {
            return Err("invalid SF2 zone or generator indices".into());
        }
        Ok(Sf2Bank {
            name,
            pcm,
            samples,
            presets,
            instruments,
            pbag: pb,
            pgo,
            pga,
            ibag: ib,
            igo,
            iga,
        })
    }

    pub fn sample_pcm(&self, sid: usize) -> &[i16] {
        let s = &self.samples[sid];
        &self.pcm[s.start..s.end]
    }

    pub fn regions(&self, pi: usize) -> Vec<Region> {
        let mut regs = Vec::new();
        let p = match self.presets.get(pi) {
            Some(p) => p,
            None => return regs,
        };
        let mut p_g = Gens::new();
        for b in p.bs..p.be {
            let zm = zone_gens(&self.pgo, &self.pga, &self.pbag, b);
            let ig = match zm.get(&G_INSTR) {
                Some(g) => *g,
                None => {
                    for (k, v) in zm {
                        p_g.insert(k, v);
                    }
                    continue;
                }
            };
            let inst = match self.instruments.get(ig.1 as usize) {
                Some(i) => i,
                None => continue,
            };
            let mut pm = p_g.clone();
            for (k, v) in zm {
                pm.insert(k, v);
            }
            let mut i_g = Gens::new();
            for ib in inst.bs..inst.be {
                let im = zone_gens(&self.igo, &self.iga, &self.ibag, ib);
                let sg = match im.get(&G_SAMPLE) {
                    Some(g) => *g,
                    None => {
                        for (k, v) in im {
                            i_g.insert(k, v);
                        }
                        continue;
                    }
                };
                let mut g = i_g.clone();
                for (k, v) in im {
                    g.insert(k, v);
                }
                let s = match self.samples.get(sg.1 as usize) {
                    Some(s) if matches!(s.typ, 1 | 2 | 4) => s,
                    _ => continue,
                };
                let (mut kl, mut kh) = match g.get(&G_KEYRANGE) {
                    Some(k) => ((k.1 & 255) as i32, ((k.1 >> 8) & 255) as i32),
                    None => (0, 127),
                };
                if let Some(pk) = pm.get(&G_KEYRANGE) {
                    kl = kl.max((pk.1 & 255) as i32);
                    kh = kh.min(((pk.1 >> 8) & 255) as i32);
                }
                let (mut vl, mut vh) = match g.get(&G_VELRANGE) {
                    Some(k) => ((k.1 & 255) as i32, ((k.1 >> 8) & 255) as i32),
                    None => (0, 127),
                };
                if let Some(pv) = pm.get(&G_VELRANGE) {
                    vl = vl.max((pv.1 & 255) as i32);
                    vh = vh.min(((pv.1 >> 8) & 255) as i32);
                }
                if kl > kh || vl > vh {
                    continue;
                }
                let mut root = gn(&g, G_ROOT, -1);
                if !(0..=127).contains(&root) {
                    root = if s.key > 127 { 60 } else { s.key as i32 };
                }
                let l = (s.end - s.start) as i64;
                let st = clampi(gn(&g, G_OFFS, 0) as i64 + 32768 * gn(&g, G_OFFSC, 0) as i64, 0, l - 1);
                let ls = clampi(s.ls - s.start as i64 + gn(&g, G_OFFLS, 0) as i64 + 32768 * gn(&g, G_OFFLSC, 0) as i64, 0, l - 1);
                let le = clampi(s.le - s.start as i64 + gn(&g, G_OFFLE, 0) as i64 + 32768 * gn(&g, G_OFFLEC, 0) as i64, ls + 1, l);
                let md = (g.get(&G_MODES).map(|x| x.1).unwrap_or(0) & 3) as u8;
                let rate = if s.rate == 0 { 44100 } else { s.rate };
                let r = rate as f64;
                let attn = clamp((gn(&g, G_ATTN, 0) + gn(&pm, G_ATTN, 0)) as f64, 0.0, 1440.0);
                regs.push(Region {
                    sid: sg.1 as usize,
                    kl,
                    kh,
                    vl,
                    vh,
                    root,
                    coarse: gn(&g, G_COARSE, 0) + gn(&pm, G_COARSE, 0),
                    fine: gn(&g, G_FINE, 0) + gn(&pm, G_FINE, 0) + s.corr as i32,
                    gain: 10f64.powf(-attn / 200.0),
                    pan: clamp((gn(&g, G_PAN, 0) + gn(&pm, G_PAN, 0)) as f64, -500.0, 500.0) / 1000.0,
                    scale: if g.contains_key(&G_SCALE) { gn(&g, G_SCALE, 100) as f64 } else { 100.0 },
                    excl: g.get(&G_EXCL).map(|x| x.1).unwrap_or(0),
                    modes: md,
                    looped: (md == 1 || md == 3) && (le - ls) >= 8,
                    off: st as f64 / r,
                    ls: ls as f64 / r,
                    le: le as f64 / r,
                    rate,
                    atk: tc2s(gn(&g, G_ATK, -12000) + gn(&pm, G_ATK, 0), 0.001, 8.0),
                    dec: tc2s(gn(&g, G_DEC, -12000), 0.001, 20.0),
                    sus: 10f64.powf(-clamp(gn(&g, G_SUS, 0) as f64, 0.0, 1000.0) / 200.0),
                    rel: tc2s(gn(&g, G_REL, -12000) + gn(&pm, G_REL, 0), 0.005, 6.0),
                });
            }
        }
        regs
    }
}

// ---------------------------------------------------------------- demo SF2 writer

fn cc(s: &str) -> Vec<u8> {
    let mut a = vec![0u8; 4];
    for (i, b) in s.bytes().take(4).enumerate() {
        a[i] = b;
    }
    a
}
fn u16b(v: i32) -> Vec<u8> {
    ((v & 0xFFFF) as u16).to_le_bytes().to_vec()
}
fn u32b(v: u32) -> Vec<u8> {
    v.to_le_bytes().to_vec()
}
fn u8b(v: i32) -> Vec<u8> {
    vec![(v & 255) as u8]
}
fn sb(s: &str, n: usize) -> Vec<u8> {
    let len = if n > 0 { n } else { s.len() + 1 };
    let mut a = vec![0u8; len];
    for (i, b) in s.bytes().take(len - 1).enumerate() {
        a[i] = b & 127;
    }
    a
}
fn cat(ps: &[Vec<u8>]) -> Vec<u8> {
    ps.iter().flatten().copied().collect()
}
fn chunk(id: &str, p: &[u8]) -> Vec<u8> {
    let mut h = cc(id);
    h.extend((p.len() as u32).to_le_bytes());
    h.extend(p);
    if p.len() & 1 == 1 {
        h.push(0);
    }
    h
}
fn list(ty: &str, ps: &[Vec<u8>]) -> Vec<u8> {
    let mut body = cc(ty);
    body.extend(cat(ps));
    chunk("LIST", &body)
}
fn bag(g: usize) -> Vec<u8> {
    cat(&[u16b(g as i32), u16b(0)])
}
fn gen(op: u16, am: i32) -> Vec<u8> {
    cat(&[u16b(op as i32), u16b(am)])
}

pub fn build_demo_sf2() -> Vec<u8> {
    let defs = [("Lab Sub Bass", "sub"), ("Lab Strings", "strings"), ("Lab Pluck", "pluck"), ("Lab Saw Lead", "sawb")];
    let ranges = [(0, 47), (48, 71), (72, 127)];
    let mut pcm_parts: Vec<Vec<i16>> = Vec::new();
    let mut total = 0usize;
    let (mut shdrs, mut insts, mut ibags, mut igens): (Vec<Vec<u8>>, Vec<Vec<u8>>, Vec<Vec<u8>>, Vec<Vec<u8>>) =
        (vec![], vec![], vec![], vec![]);
    let (mut zone_base, mut sid) = (0usize, 0i32);
    for (name, tid) in defs.iter() {
        let tb = timbre_by_id(tid).unwrap();
        insts.push(cat(&[sb(name, 20), u16b(zone_base as i32)]));
        for (zi, root) in ROOTS.iter().enumerate() {
            let pcm = f2i(&synth_tone(tb, 440.0 * 2f64.powf((*root as f64 - 69.0) / 12.0)));
            let base = total;
            total += pcm.len();
            let n = pcm.len();
            pcm_parts.push(pcm);
            shdrs.push(cat(&[
                sb(&format!("{} {}", tid, root), 20),
                u32b(base as u32),
                u32b((base + n) as u32),
                u32b((base + if tb.looped { LA } else { 0 }) as u32),
                u32b((base + if tb.looped { LB } else { n }) as u32),
                u32b(SR),
                u8b(*root),
                u8b(0),
                u16b(0),
                u16b(1),
            ]));
            ibags.push(bag(igens.len()));
            igens.push(gen(G_KEYRANGE, ranges[zi].0 | (ranges[zi].1 << 8)));
            igens.push(gen(G_ROOT, *root));
            igens.push(gen(G_MODES, if tb.looped { 1 } else { 0 }));
            igens.push(gen(G_REL, round_half_up(1200.0 * (if tb.rel > 0.0 { tb.rel } else { 0.1 }).log2()) as i32));
            if tb.atk > 0.02 {
                igens.push(gen(G_ATK, round_half_up(1200.0 * tb.atk.log2()) as i32));
            }
            igens.push(gen(G_SAMPLE, sid));
            sid += 1;
            zone_base += 1;
        }
    }
    insts.push(cat(&[sb("Lab Drums", 20), u16b(zone_base as i32)]));
    for (di, d) in DRUMS.iter().enumerate() {
        let dk = DRUM_KEYS[di];
        let pcm = f2i(&synth_drum(d.0));
        let base = total;
        let n = pcm.len();
        total += n;
        pcm_parts.push(pcm);
        shdrs.push(cat(&[
            sb(d.0, 20),
            u32b(base as u32),
            u32b((base + n) as u32),
            u32b(base as u32),
            u32b((base + n) as u32),
            u32b(SR),
            u8b(dk),
            u8b(0),
            u16b(0),
            u16b(1),
        ]));
        ibags.push(bag(igens.len()));
        igens.push(gen(G_KEYRANGE, dk | (dk << 8)));
        igens.push(gen(G_ROOT, dk));
        igens.push(gen(G_SCALE, 0));
        igens.push(gen(G_MODES, 0));
        igens.push(gen(G_REL, -5400));
        igens.push(gen(G_SAMPLE, sid));
        sid += 1;
        zone_base += 1;
    }
    let mut pcm: Vec<i16> = pcm_parts.into_iter().flatten().collect();
    pcm.extend(std::iter::repeat(0).take(46));
    let pcm_bytes: Vec<u8> = pcm.iter().flat_map(|s| s.to_le_bytes()).collect();
    insts.push(cat(&[sb("EOI", 20), u16b(zone_base as i32)]));
    ibags.push(bag(igens.len()));
    igens.push(gen(0, 0));
    shdrs.push(vec![0u8; 46]);

    let presets = [("Lab Sub Bass", 0, 0), ("Lab Strings", 0, 1), ("Lab Pluck", 0, 2), ("Lab Saw Lead", 0, 3), ("Lab Drums", 128, 0)];
    let (mut phdrs, mut pbags, mut pgens) = (vec![], vec![], vec![]);
    for (i, p) in presets.iter().enumerate() {
        phdrs.push(cat(&[sb(p.0, 20), u16b(p.2), u16b(p.1), u16b(i as i32), u32b(0), u32b(0), u32b(0)]));
        pbags.push(bag(i));
        pgens.push(gen(G_INSTR, i as i32));
    }
    phdrs.push(cat(&[sb("EOP", 20), u16b(0), u16b(0), u16b(presets.len() as i32), u32b(0), u32b(0), u32b(0)]));
    pbags.push(bag(presets.len()));
    pgens.push(gen(0, 0));

    let info = list(
        "INFO",
        &[chunk("ifil", &cat(&[u16b(2), u16b(1)])), chunk("INAM", &sb("SF2 LAB Demo", 0)), chunk("ISFT", &sb("SF2 LAB", 0))],
    );
    let sdta = list("sdta", &[chunk("smpl", &pcm_bytes)]);
    let pdta = list(
        "pdta",
        &[
            chunk("phdr", &cat(&phdrs)),
            chunk("pbag", &cat(&pbags)),
            chunk("pmod", &[0u8; 10]),
            chunk("pgen", &cat(&pgens)),
            chunk("inst", &cat(&insts)),
            chunk("ibag", &cat(&ibags)),
            chunk("imod", &[0u8; 10]),
            chunk("igen", &cat(&igens)),
            chunk("shdr", &cat(&shdrs)),
        ],
    );
    chunk("RIFF", &cat(&[cc("sfbk"), info, sdta, pdta]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_roundtrip() {
        let data = build_demo_sf2();
        let b = Sf2Bank::parse(&data).expect("parse");
        assert_eq!(b.name, "SF2 LAB Demo");
        assert_eq!(b.presets.len(), 5);
        assert_eq!(b.presets[4].bank, 128);
        let counts: Vec<usize> = (0..5).map(|i| b.regions(i).len()).collect();
        assert_eq!(counts, vec![3, 3, 3, 3, 5]);
        // у ударных диапазон клавиш = одна нота GM
        let d = b.regions(4);
        assert!(d.iter().all(|r| r.kl == r.kh && r.root == r.kl));
    }

    #[test]
    fn rejects_invalid_sample_bounds() {
        let mut data = build_demo_sf2();
        let shdr = data.windows(4).position(|w| w == b"shdr").expect("shdr");
        // First sample starts at the end of the PCM address space.
        data[shdr + 8 + 20..shdr + 8 + 24].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(Sf2Bank::parse(&data).is_err());
    }

    #[test]
    fn rejects_truncated_riff() {
        let mut data = build_demo_sf2();
        data.pop();
        assert!(Sf2Bank::parse(&data).is_err());
    }

    #[test]
    fn rejects_invalid_zone_indices() {
        let mut data = build_demo_sf2();
        let phdr = data.windows(4).position(|w| w == b"phdr").expect("phdr");
        data[phdr + 8 + 24..phdr + 8 + 26].copy_from_slice(&u16::MAX.to_le_bytes());
        assert!(Sf2Bank::parse(&data).is_err());
    }

    #[test]
    fn rejects_garbage() {
        assert!(Sf2Bank::parse(b"not a soundfont at all").is_err());
    }
}
