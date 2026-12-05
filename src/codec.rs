use std::io::{self, ErrorKind};

pub fn checksum(bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .fold(14_695_981_039_346_656_037, |hash, &byte| {
            (hash ^ u64::from(byte)).wrapping_mul(1_099_511_628_211)
        })
}

pub fn encode(raw: &[u8]) -> Option<Vec<u8>> {
    // shortcut: byte runs only, add stronger codecs once there is a measured corpus.
    let mut encoded = Vec::new();
    let mut start = 0;
    while start < raw.len() {
        let byte = raw[start];
        let mut end = start + 1;
        while end < raw.len() && end - start < 255 && raw[end] == byte {
            end += 1;
        }
        if encoded.len() + 2 >= raw.len() {
            return None;
        }
        encoded.extend([
            u8::try_from(end - start).expect("byte run is bounded"),
            byte,
        ]);
        start = end;
    }
    Some(encoded)
}

pub fn decode(encoded: &[u8], raw_len: usize) -> io::Result<Vec<u8>> {
    let mut raw = Vec::with_capacity(raw_len);
    let mut runs = encoded.chunks_exact(2);
    for run in &mut runs {
        let len = usize::from(run[0]);
        if len == 0 || raw.len() + len > raw_len {
            return Err(io::Error::new(ErrorKind::InvalidData, "invalid byte run"));
        }
        raw.resize(raw.len() + len, run[1]);
    }
    if !runs.remainder().is_empty() || raw.len() != raw_len {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            "incorrect byte-run length",
        ));
    }
    Ok(raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byte_runs_round_trip_and_store_incompressible_blocks() {
        let raw = [vec![1; 256], vec![2; 255], vec![3; 13]].concat();
        let encoded = encode(&raw).unwrap();
        assert_eq!(encoded, [255, 1, 1, 1, 255, 2, 13, 3]);
        assert_eq!(decode(&encoded, raw.len()).unwrap(), raw);
        assert!(encode(&[1, 2, 3, 4, 5]).is_none());
        assert!(decode(&[0, 3], 1).is_err());
        assert!(decode(&[2, 3], 1).is_err());
        assert!(decode(&[1, 3], 2).is_err());
        assert!(decode(&[1], 1).is_err());
    }
}
