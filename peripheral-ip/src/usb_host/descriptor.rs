use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Pipe {
    pub ep: u8,
    pub size: u8,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Cdc {
    pub interface: u8,
    pub input: Pipe,
    pub output: Pipe,
    pub extra: u8,
}
#[derive(Default)]
struct Interface {
    acm: bool,
    data: bool,
    slave: Option<u8>,
    iad: Option<u8>,
    input: Option<Pipe>,
    output: Option<Pipe>,
}
pub(super) fn header(b: &[u8]) -> Result<usize, Status> {
    if b.len() < 9 || b[0] != 9 || b[1] != 2 || b[5] == 0 {
        return Err(Status::Malformed);
    }
    let len = u16::from_le_bytes([b[2], b[3]]) as usize;
    if len < 9 {
        return Err(Status::Malformed);
    }
    Ok(len)
}
/// Union descriptors take precedence over adjacency. Never pair interfaces
/// across IAD boundaries, even if their numbers happen to be consecutive.
pub(super) fn parse(b: &[u8]) -> Result<Option<Cdc>, Status> {
    if header(b)? != b.len() {
        return Err(Status::Malformed);
    }
    let mut interfaces = std::collections::BTreeMap::<u8, Interface>::new();
    let mut functions = Vec::new();
    let mut groups = [None; 256];
    let mut current = None;
    let mut rest = &b[9..];
    while !rest.is_empty() {
        let n = rest[0] as usize;
        if n < 2 || n > rest.len() {
            return Err(Status::Malformed);
        }
        let (d, tail) = rest.split_at(n);
        rest = tail;
        match d[1] {
            11 => {
                if n < 8 || d[3] == 0 {
                    return Err(Status::Malformed);
                }
                let first = d[2] as usize;
                for id in groups
                    .get_mut(first..first + d[3] as usize)
                    .ok_or(Status::Malformed)?
                {
                    if id.replace(d[2]).is_some() {
                        return Err(Status::Malformed);
                    }
                }
                current = None;
            }
            4 => {
                if n < 9 {
                    return Err(Status::Malformed);
                }
                current = (d[3] == 0).then_some(d[2]);
                if let Some(i) = current {
                    let iface = Interface {
                        acm: d[5..7] == [2, 2],
                        data: d[5] == 10,
                        iad: groups[i as usize],
                        ..Default::default()
                    };
                    if iface.acm {
                        functions.push(i)
                    }
                    if interfaces.insert(i, iface).is_some() {
                        return Err(Status::Malformed);
                    }
                }
            }
            36 if d.get(2) == Some(&6) => {
                if let Some(i) = current {
                    let iface = interfaces.get_mut(&i).unwrap();
                    if iface.acm {
                        if n < 5 || d[3] != i {
                            return Err(Status::Malformed);
                        }
                        iface.slave = Some(d[4]);
                    }
                }
            }
            5 => {
                if n < 7 {
                    return Err(Status::Malformed);
                }
                if let Some(i) = current {
                    let iface = interfaces.get_mut(&i).unwrap();
                    if iface.data && d[3] & 3 == 2 {
                        let p = Pipe {
                            ep: d[2] & 15,
                            size: d[4],
                        };
                        if p.ep == 0
                            || d[2] & 0x70 != 0
                            || d[5] != 0
                            || !matches!(p.size, 8 | 16 | 32 | 64)
                        {
                            return Err(Status::Malformed);
                        }
                        let slot = if d[2] & 128 != 0 {
                            &mut iface.input
                        } else {
                            &mut iface.output
                        };
                        if slot.replace(p).is_some() {
                            return Err(Status::Malformed);
                        }
                    }
                }
            }
            2 => return Err(Status::Malformed),
            _ => {}
        }
    }
    if interfaces.len() != usize::from(b[4]) {
        return Err(Status::Malformed);
    }
    let mut result: Option<Cdc> = None;
    for i in functions {
        let c = &interfaces[&i];
        let Some(data) = c
            .slave
            .or_else(|| i.checked_add(1))
            .and_then(|s| interfaces.get(&s))
        else {
            continue;
        };
        if !data.data || data.iad != c.iad {
            continue;
        }
        if let (Some(input), Some(output)) = (data.input, data.output) {
            if let Some(first) = &mut result {
                first.extra += 1
            } else {
                result = Some(Cdc {
                    interface: i,
                    input,
                    output,
                    extra: 0,
                })
            }
        }
    }
    Ok(result)
}
