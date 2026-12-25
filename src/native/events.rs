//! Reads events that Windows has written into its logs. Every user may read
//! the System log and the Application log.
use windows::{
    Win32::{
        Foundation::{ERROR_INSUFFICIENT_BUFFER, FILETIME},
        System::EventLog::*,
    },
    core::{HSTRING, Owned, PCWSTR, Result},
};

/// A value of an event. Other kinds are not asked for.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Value {
    Number(u32),
    /// Seconds since 1970.
    Time(f64),
    Text(String),
    Bytes(Vec<u8>),
}

impl Value {
    pub(super) fn number(&self) -> Option<u32> {
        match self {
            Self::Number(n) => Some(*n),
            _ => None,
        }
    }

    pub(super) fn time(&self) -> Option<f64> {
        match self {
            Self::Time(at) => Some(*at),
            _ => None,
        }
    }
}

pub(super) fn seconds(time: FILETIME) -> f64 {
    let ticks = u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime);
    ticks as f64 / 1e7 - 11_644_473_600.0
}

/// The values at these paths of every event that the query finds, from the
/// earliest to the latest, but no more than `most`.
pub(super) fn read(
    log: &str,
    query: &str,
    paths: &[PCWSTR],
    most: usize,
) -> Result<Vec<Vec<Option<Value>>>> {
    let flags = EvtQueryChannelPath.0 | EvtQueryForwardDirection.0;
    let (log, query) = (HSTRING::from(log), HSTRING::from(query));
    let found = unsafe { Owned::new(EvtQuery(None, &log, &query, flags)?) };
    let context = unsafe { EvtCreateRenderContext(Some(paths), EvtRenderContextValues.0)? };
    let context = unsafe { Owned::new(context) };
    let mut all = Vec::new();
    let mut place = vec![EVT_VARIANT::default(); 32];
    loop {
        let (mut events, mut count) = ([0; 32], 0);
        // An error is also the end of the list.
        if unsafe { EvtNext(*found, &mut events, 2000, 0, &mut count) }.is_err() {
            return Ok(all);
        }
        for event in &events[..count as usize] {
            let event = unsafe { Owned::new(EVT_HANDLE(*event)) };
            all.extend(values(*context, *event, &mut place, paths.len()));
        }
        if all.len() >= most {
            all.truncate(most);
            return Ok(all);
        }
    }
}

fn values(
    context: EVT_HANDLE,
    event: EVT_HANDLE,
    place: &mut Vec<EVT_VARIANT>,
    wanted: usize,
) -> Option<Vec<Option<Value>>> {
    let (mut used, mut count) = (0, 0);
    let mut render = |place: &mut Vec<EVT_VARIANT>, used: &mut u32| unsafe {
        let size = size_of_val(place.as_slice()) as u32;
        let to = Some(place.as_mut_ptr().cast());
        let kind = EvtRenderEventValues.0;
        EvtRender(Some(context), event, kind, size, to, used, &mut count)
    };
    if let Err(error) = render(place, &mut used) {
        if error.code() != ERROR_INSUFFICIENT_BUFFER.to_hresult() {
            return None;
        }
        // The words of the event stand behind the values.
        let needed = (used as usize).div_ceil(size_of::<EVT_VARIANT>());
        place.resize(needed, EVT_VARIANT::default());
        render(place, &mut used).ok()?;
    }
    let found = place.get(..count as usize)?;
    (found.len() == wanted).then(|| found.iter().map(value).collect())
}

/// The pointers of a value lead into the same buffer, which is still there.
fn value(from: &EVT_VARIANT) -> Option<Value> {
    let is = |kind: EVT_VARIANT_TYPE| from.Type == kind.0 as u32;
    let to = &from.Anonymous;
    unsafe {
        if is(EvtVarTypeUInt16) {
            Some(Value::Number(to.UInt16Val.into()))
        } else if is(EvtVarTypeUInt32) || is(EvtVarTypeHexInt32) {
            Some(Value::Number(to.UInt32Val))
        } else if is(EvtVarTypeFileTime) {
            let ticks = to.FileTimeVal;
            Some(Value::Time(seconds(FILETIME {
                dwLowDateTime: ticks as u32,
                dwHighDateTime: (ticks >> 32) as u32,
            })))
        } else if is(EvtVarTypeString) && !to.StringVal.is_null() {
            to.StringVal.to_string().ok().map(Value::Text)
        } else if from.Type == EvtVarTypeString.0 as u32 | EVT_VARIANT_TYPE_ARRAY {
            // Several words without names come together. The first one says who.
            let first = (from.Count > 0).then(|| *to.StringArr)?;
            (!first.is_null()).then(|| first.to_string().ok().map(Value::Text))?
        } else if is(EvtVarTypeBinary) && !to.BinaryVal.is_null() {
            let bytes = std::slice::from_raw_parts(to.BinaryVal, from.Count as usize);
            Some(Value::Bytes(bytes.to_vec()))
        } else {
            None
        }
    }
}
