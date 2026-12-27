//! FPP dictionary types and Fw big-endian serialization.
//! Enum values use constant names. Structs use member names, arrays use lists.

use serde::Deserialize;
pub use serde_json::Value;
use std::collections::BTreeMap;

type Result<T> = std::result::Result<T, String>;

#[derive(Debug, PartialEq)]
pub struct Time {
    pub base: u16,
    pub context: u8,
    pub seconds: u32,
    pub microseconds: u32,
}

#[derive(Debug, PartialEq)]
pub struct Event {
    pub name: String,
    pub severity: String,
    pub time: Time,
    pub args: Vec<Value>,
}

#[derive(Debug, PartialEq)]
pub struct Sample {
    pub name: String,
    pub time: Time,
    pub value: Value,
}

#[derive(Debug, PartialEq)]
pub enum Downlink {
    Event(Event),
    Telemetry(Vec<Sample>),
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Dictionary {
    commands: Vec<Command>,
    events: Vec<Log>,
    telemetry_channels: Vec<Channel>,
    type_definitions: Vec<Definition>,
}

#[derive(Deserialize)]
struct Command {
    name: String,
    opcode: u64,
    #[serde(rename = "formalParams")]
    params: Vec<Param>,
}

#[derive(Deserialize)]
struct Log {
    name: String,
    id: u64,
    severity: String,
    #[serde(rename = "formalParams")]
    params: Vec<Param>,
}

#[derive(Deserialize)]
struct Channel {
    name: String,
    id: u64,
    #[serde(rename = "type")]
    ty: Type,
}

#[derive(Deserialize)]
struct Definition {
    #[serde(rename = "qualifiedName")]
    name: String,
    #[serde(flatten)]
    ty: Type,
}

#[derive(Deserialize)]
struct Param {
    #[serde(rename = "type")]
    ty: Type,
}

#[derive(Deserialize)]
struct Member {
    index: usize,
    #[serde(rename = "type")]
    ty: Type,
    size: Option<usize>,
}

#[derive(Deserialize)]
struct Constant {
    name: String,
    value: Value,
}

#[derive(Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
enum Type {
    Integer {
        size: usize,
        signed: bool,
    },
    Float {
        size: usize,
    },
    Bool,
    String {
        size: usize,
    },
    QualifiedIdentifier {
        name: String,
    },
    Alias {
        #[serde(rename = "type")]
        ty: Box<Type>,
    },
    Enum {
        representation_type: Box<Type>,
        enumerated_constants: Vec<Constant>,
    },
    Array {
        size: usize,
        element_type: Box<Type>,
    },
    Struct {
        members: BTreeMap<String, Member>,
    },
}

fn take<const N: usize>(input: &mut &[u8]) -> Result<[u8; N]> {
    Ok(input
        .split_off(..N)
        .ok_or_else(|| format!("short buffer: need {N} bytes"))?
        .try_into()
        .unwrap())
}

fn time(input: &mut &[u8]) -> Result<Time> {
    Ok(Time {
        base: u16::from_be_bytes(take(input)?),
        context: take::<1>(input)?[0],
        seconds: u32::from_be_bytes(take(input)?),
        microseconds: u32::from_be_bytes(take(input)?),
    })
}

fn width(size: usize) -> Result<usize> {
    match size {
        8 | 16 | 32 | 64 => Ok(size / 8),
        _ => Err(format!("unsupported integer width {size}")),
    }
}

fn ordered(members: &BTreeMap<String, Member>) -> Vec<(&String, &Member)> {
    let mut fields: Vec<_> = members.iter().collect();
    fields.sort_by_key(|(_, m)| m.index);
    fields
}

impl Dictionary {
    pub fn parse(json: &str) -> Result<Self> {
        serde_json::from_str(json).map_err(|e| e.to_string())
    }

    fn named(&self, name: &str) -> Result<&Type> {
        self.type_definitions
            .iter()
            .find(|d| d.name == name)
            .map(|d| &d.ty)
            .ok_or_else(|| format!("unknown type {name}"))
    }

    fn command(&self, name: &str) -> Result<&Command> {
        self.commands
            .iter()
            .find(|c| c.name == name)
            .ok_or_else(|| format!("unknown command {name}"))
    }

    pub fn opcode(&self, name: &str) -> Result<u64> {
        Ok(self.command(name)?.opcode)
    }

    pub fn encode_command(&self, name: &str, args: &[Value]) -> Result<Vec<u8>> {
        let cmd = self.command(name)?;
        if cmd.params.len() != args.len() {
            return Err(format!(
                "{name}: expected {} arguments, got {}",
                cmd.params.len(),
                args.len()
            ));
        }
        let mut out = 0u16.to_be_bytes().to_vec();
        self.write(self.named("FwOpcodeType")?, &cmd.opcode.into(), &mut out, 0)?;
        for (i, (param, arg)) in cmd.params.iter().zip(args).enumerate() {
            self.write(&param.ty, arg, &mut out, 0)
                .map_err(|e| format!("{name} argument {i}: {e}"))?;
        }
        Ok(out)
    }

    pub fn decode(&self, mut input: &[u8]) -> Result<Downlink> {
        match u16::from_be_bytes(take(&mut input)?) {
            1 => {
                let mut samples = Vec::new();
                loop {
                    let id = self.unsigned("FwChanIdType", &mut input, 0)?;
                    let channel = self
                        .telemetry_channels
                        .iter()
                        .find(|c| c.id == id)
                        .ok_or_else(|| format!("unknown channel {id:#x}"))?;
                    samples.push(Sample {
                        name: channel.name.clone(),
                        time: time(&mut input)?,
                        value: self.read(&channel.ty, &mut input, 0)?,
                    });
                    if input.is_empty() {
                        return Ok(Downlink::Telemetry(samples));
                    }
                }
            }
            2 => {
                let id = self.unsigned("FwEventIdType", &mut input, 0)?;
                let event = self
                    .events
                    .iter()
                    .find(|e| e.id == id)
                    .ok_or_else(|| format!("unknown event {id:#x}"))?;
                let time = time(&mut input)?;
                let args = event
                    .params
                    .iter()
                    .map(|p| self.read(&p.ty, &mut input, 0))
                    .collect::<Result<_>>()?;
                if !input.is_empty() {
                    return Err(format!("{}: {} leftover bytes", event.name, input.len()));
                }
                Ok(Downlink::Event(Event {
                    name: event.name.clone(),
                    severity: event.severity.clone(),
                    time,
                    args,
                }))
            }
            other => Err(format!("unknown downlink descriptor {other}")),
        }
    }

    fn unsigned(&self, name: &str, input: &mut &[u8], depth: usize) -> Result<u64> {
        self.read(self.named(name)?, input, depth)?
            .as_u64()
            .ok_or_else(|| format!("invalid {name}"))
    }

    fn write(&self, ty: &Type, v: &Value, out: &mut Vec<u8>, depth: usize) -> Result<()> {
        if depth > 64 {
            return Err("recursive dictionary type".into());
        }
        let next = depth + 1;
        let invalid = || format!("invalid value {v}");
        match ty {
            Type::Alias { ty } => self.write(ty, v, out, next)?,
            Type::QualifiedIdentifier { name } => self.write(self.named(name)?, v, out, next)?,
            Type::Integer { size, signed } => {
                let n = width(*size)?;
                let x = if *signed {
                    i128::from(v.as_i64().ok_or_else(invalid)?)
                } else {
                    i128::from(v.as_u64().ok_or_else(invalid)?)
                };
                let limit = 1i128 << (size - usize::from(*signed));
                if x < -limit || x >= limit {
                    return Err(format!("{v} out of range for {size} bits"));
                }
                out.extend(&x.to_be_bytes()[16 - n..]);
            }
            Type::Bool => out.push(if v.as_bool().ok_or_else(invalid)? {
                255
            } else {
                0
            }),
            Type::Float { size: 32 } => {
                let f = v.as_f64().ok_or_else(invalid)? as f32;
                if !f.is_finite() {
                    return Err(invalid());
                }
                out.extend(f.to_be_bytes());
            }
            Type::Float { size: 64 } => out.extend(v.as_f64().ok_or_else(invalid)?.to_be_bytes()),
            Type::Float { size } => return Err(format!("unsupported float width {size}")),
            Type::String { size } => {
                let s = v.as_str().ok_or_else(invalid)?;
                if s.len() > *size {
                    return Err(format!("string exceeds {size} bytes"));
                }
                self.write(self.named("FwSizeStoreType")?, &s.len().into(), out, next)?;
                out.extend(s.as_bytes());
            }
            Type::Enum {
                representation_type,
                enumerated_constants,
            } => {
                let c = enumerated_constants
                    .iter()
                    .find(|c| v == &c.name)
                    .ok_or_else(|| format!("unknown enum constant {v}"))?;
                self.write(representation_type, &c.value, out, next)?;
            }
            Type::Array { element_type, size } => {
                self.write_array(element_type, *size, v, out, next)?
            }
            Type::Struct { members } => {
                let obj = v
                    .as_object()
                    .filter(|o| o.len() == members.len())
                    .ok_or_else(invalid)?;
                for (name, m) in ordered(members) {
                    let field = obj.get(name).ok_or_else(invalid)?;
                    if let Some(n) = m.size {
                        self.write_array(&m.ty, n, field, out, next)?;
                    } else {
                        self.write(&m.ty, field, out, next)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn write_array(
        &self,
        ty: &Type,
        n: usize,
        v: &Value,
        out: &mut Vec<u8>,
        depth: usize,
    ) -> Result<()> {
        let elements = v
            .as_array()
            .filter(|a| a.len() == n)
            .ok_or_else(|| format!("expected array of length {n}"))?;
        for item in elements {
            self.write(ty, item, out, depth)?;
        }
        Ok(())
    }

    fn read(&self, ty: &Type, input: &mut &[u8], depth: usize) -> Result<Value> {
        if depth > 64 {
            return Err("recursive dictionary type".into());
        }
        let next = depth + 1;
        let array = |ty: &Type, n: usize, input: &mut &[u8]| {
            (0..n)
                .map(|_| self.read(ty, input, next))
                .collect::<Result<Vec<_>>>()
                .map(Value::Array)
        };
        Ok(match ty {
            Type::Alias { ty } => self.read(ty, input, next)?,
            Type::QualifiedIdentifier { name } => self.read(self.named(name)?, input, next)?,
            Type::Integer { size, signed } => {
                let n = width(*size)?;
                let bytes = input.split_off(..n).ok_or("short integer buffer")?;
                let mut buf = [if *signed && bytes[0] >= 128 { 255 } else { 0 }; 8];
                buf[8 - n..].copy_from_slice(bytes);
                if *signed {
                    i64::from_be_bytes(buf).into()
                } else {
                    u64::from_be_bytes(buf).into()
                }
            }
            Type::Bool => match take::<1>(input)?[0] {
                0 => false.into(),
                255 => true.into(),
                b => return Err(format!("invalid bool {b}")),
            },
            Type::Float { size } => {
                let f = match size {
                    32 => f32::from_be_bytes(take(input)?) as f64,
                    64 => f64::from_be_bytes(take(input)?),
                    _ => return Err(format!("unsupported float width {size}")),
                };
                serde_json::Number::from_f64(f)
                    .ok_or("non-finite float")?
                    .into()
            }
            Type::String { size } => {
                let n = self.unsigned("FwSizeStoreType", input, next)?;
                if n > *size as u64 {
                    return Err(format!("string length {n} exceeds {size}"));
                }
                std::str::from_utf8(input.split_off(..n as usize).ok_or("short string buffer")?)
                    .map_err(|e| e.to_string())?
                    .into()
            }
            Type::Enum {
                representation_type,
                enumerated_constants,
            } => {
                let value = self.read(representation_type, input, next)?;
                let c = enumerated_constants
                    .iter()
                    .find(|c| c.value == value)
                    .ok_or_else(|| format!("unknown enum value {value}"))?;
                c.name.clone().into()
            }
            Type::Array { size, element_type } => array(element_type, *size, input)?,
            Type::Struct { members } => {
                let mut obj = serde_json::Map::new();
                for (name, m) in ordered(members) {
                    let field = if let Some(n) = m.size {
                        array(&m.ty, n, input)?
                    } else {
                        self.read(&m.ty, input, next)?
                    };
                    obj.insert(name.clone(), field);
                }
                Value::Object(obj)
            }
        })
    }
}
