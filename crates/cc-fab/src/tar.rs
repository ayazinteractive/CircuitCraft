//! A .tgz file without compression: a tar archive in stored gzip blocks.

fn crc(data: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for (i, t) in (0u32..).zip(&mut table) {
        *t = (0..8).fold(i, |c, _| (c >> 1) ^ (0xedb8_8320 & (c & 1).wrapping_neg()));
    }
    !data
        .iter()
        .fold(!0, |c, b| (c >> 8) ^ table[usize::from((c as u8) ^ b)])
}
pub(crate) fn tgz(files: &[(String, Vec<u8>)], seconds: u64) -> Result<Vec<u8>, String> {
    let mut tar = Vec::new();
    for (name, data) in files {
        if name.len() > 100 {
            return Err(format!("the name is too long for the archive: {name}"));
        }
        let mut head = [0u8; 512];
        let size = format!("{:011o}", data.len());
        let time = format!("{seconds:011o}");
        for (at, text) in [
            (0, name.as_str()),
            (100, "0000644"),
            (108, "0000000"),
            (116, "0000000"),
            (124, &size),
            (136, &time),
            (148, "        "),
            (156, "0"),
            (257, "ustar\x0000"),
        ] {
            head[at..at + text.len()].copy_from_slice(text.as_bytes());
        }
        let sum: u32 = head.iter().map(|b| u32::from(*b)).sum();
        head[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        tar.extend(head);
        tar.extend(data);
        tar.resize(tar.len().next_multiple_of(512), 0);
    }
    tar.resize(tar.len() + 1024, 0);
    let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 255];
    let blocks = tar.chunks(65_535).count();
    for (i, block) in (1..).zip(tar.chunks(65_535)) {
        let n = block.len() as u16;
        out.push(u8::from(i == blocks));
        out.extend(n.to_le_bytes());
        out.extend((!n).to_le_bytes());
        out.extend(block);
    }
    out.extend(crc(&tar).to_le_bytes());
    out.extend((tar.len() as u32).to_le_bytes());
    Ok(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn checksum() {
        assert_eq!(super::crc(b"123456789"), 0xcbf4_3926);
    }
}
