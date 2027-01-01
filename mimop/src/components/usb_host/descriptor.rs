use super::*;
pub(super) const DEVICE: u8 = 1;
pub(super) const CONFIGURATION: u8 = 2;
pub(super) const DEVICE_LENGTH: u8 = 18;
pub(super) const CONFIG_LENGTH: u8 = 9;
const INTERFACE: u8 = 4;
const ENDPOINT: u8 = 5;
const INTERFACE_ASSOCIATION: u8 = 11;
const CS_INTERFACE: u8 = 0x24;
const CDC_UNION: u8 = 6;
const COMMUNICATIONS: u8 = 2;
const ACM: u8 = 2;
const CDC_DATA: u8 = 10;
const BULK: u8 = 2;
const TRANSFER_TYPE: u8 = 3;
const ENDPOINT_NUMBER: u8 = 15;
const RESERVED: u8 = 0x70;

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
    if b.len() < CONFIG_LENGTH as usize
        || b[0] != CONFIG_LENGTH
        || b[1] != CONFIGURATION
        || b[5] == 0
    {
        return Err(Status::Malformed);
    }
    let len = u16::from_le_bytes([b[2], b[3]]) as usize;
    if len < CONFIG_LENGTH as usize {
        return Err(Status::Malformed);
    }
    Ok(len)
}
/// Union descriptors take precedence over adjacency. Never pair interfaces
/// across IAD boundaries, even if their numbers happen to be consecutive.
pub(super) fn parse(b: &[u8]) -> Result<Option<Cdc>, Status> {
    selected(b, &Default::default(), None).map(|(cdc, _)| cdc)
}
pub(super) fn selected(
    b: &[u8],
    alternates: &std::collections::BTreeMap<u8, u8>,
    changed: Option<u8>,
) -> Result<(Option<Cdc>, u32), Status> {
    let mut endpoints = 0;
    if header(b)? != b.len() {
        return Err(Status::Malformed);
    }
    let mut interfaces = std::collections::BTreeMap::<u8, Interface>::new();
    let mut functions = Vec::new();
    let mut groups = [None; 256];
    let mut current = None;
    let mut rest = &b[CONFIG_LENGTH as usize..];
    while !rest.is_empty() {
        let n = rest[0] as usize;
        if n < 2 || n > rest.len() {
            return Err(Status::Malformed);
        }
        let (d, tail) = rest.split_at(n);
        rest = tail;
        match d[1] {
            INTERFACE_ASSOCIATION => {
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
            INTERFACE => {
                if n < 9 {
                    return Err(Status::Malformed);
                }
                current = (d[3] == *alternates.get(&d[2]).unwrap_or(&0)).then_some(d[2]);
                if let Some(i) = current {
                    let iface = Interface {
                        acm: d[5..7] == [COMMUNICATIONS, ACM],
                        data: d[5] == CDC_DATA,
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
            CS_INTERFACE if d.get(2) == Some(&CDC_UNION) => {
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
            ENDPOINT => {
                if n < 7 {
                    return Err(Status::Malformed);
                }
                if let Some(i) = current {
                    if Some(i) == changed {
                        endpoints |= super::raw::mask(d[2])
                    }
                    let iface = interfaces.get_mut(&i).unwrap();
                    if iface.data && d[3] & TRANSFER_TYPE == BULK {
                        let p = Pipe {
                            ep: d[2] & ENDPOINT_NUMBER,
                            size: d[4],
                        };
                        if p.ep == 0
                            || d[2] & RESERVED != 0
                            || d[5] != 0
                            || !matches!(p.size, 8 | 16 | 32 | 64)
                        {
                            return Err(Status::Malformed);
                        }
                        let slot = if d[2] & DIRECTION_IN != 0 {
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
            CONFIGURATION => return Err(Status::Malformed),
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
    Ok((result, endpoints))
}
