//! gzip - compress or decompress files
//!
//! GNU zip compression utility.

use super::{get_arg, open_read, open_write_create};
use crate::io;
use alloc::vec;
use alloc::vec::Vec;

/// gzip - compress or decompress files
///
/// # Synopsis
/// ```text
/// gzip [-cdkt] [FILE...]
/// ```
///
/// # Description
/// Compress files using DEFLATE algorithm.
///
/// # Options
/// - `-d`: Decompress
/// - `-k`: Keep original file
/// - `-c`: Write to stdout
/// - `-t`: Test integrity
///
/// # Exit Status
/// - 0: Success
/// - 1: Error
pub fn gzip(argc: i32, argv: *const *const u8) -> i32 {
    let mut decompress = false;
    let mut keep = false;
    let mut stdout_mode = false;
    let mut test = false;
    let mut files: Vec<&[u8]> = Vec::new();

    for i in 1..argc {
        if let Some(arg) = unsafe { get_arg(argv, i) } {
            if arg.starts_with(b"-") {
                for &c in &arg[1..] {
                    match c {
                        b'd' => decompress = true,
                        b'k' => keep = true,
                        b'c' => stdout_mode = true,
                        b't' => test = true,
                        _ => {}
                    }
                }
            } else {
                files.push(arg);
            }
        }
    }

    // -t: decompress to nowhere
    let out = if test { -1 } else { 1 };
    decompress |= test;
    stdout_mode |= test;

    if files.is_empty() {
        // Read from stdin, write to stdout
        if decompress {
            gunzip_stream(0, out)
        } else {
            gzip_stream(0, 1)
        }
    } else {
        for &file in &files {
            if stdout_mode {
                let fd = open_read(file);
                if fd < 0 {
                    io::write_str(2, b"gzip: cannot open file\n");
                    return 1;
                }
                let result = if decompress {
                    gunzip_stream(fd, out)
                } else {
                    gzip_stream(fd, 1)
                };
                io::close(fd);
                if result != 0 {
                    return result;
                }
            } else {
                if decompress {
                    if gunzip_file(file, keep) != 0 {
                        return 1;
                    }
                } else {
                    if gzip_file(file, keep) != 0 {
                        return 1;
                    }
                }
            }
        }
        0
    }
}

/// gunzip - decompress files
pub fn gunzip(argc: i32, argv: *const *const u8) -> i32 {
    // gunzip is gzip -d
    let mut new_argv: Vec<*const u8> = Vec::new();
    new_argv.push(b"gunzip\0".as_ptr());
    new_argv.push(b"-d\0".as_ptr());
    for i in 1..argc {
        if let Some(arg) = unsafe { get_arg(argv, i) } {
            new_argv.push(arg.as_ptr());
        }
    }
    gzip(new_argv.len() as i32, new_argv.as_ptr())
}

/// zcat - decompress to stdout
pub fn zcat(argc: i32, argv: *const *const u8) -> i32 {
    // zcat is gzip -dc
    let mut new_argv: Vec<*const u8> = Vec::new();
    new_argv.push(b"zcat\0".as_ptr());
    new_argv.push(b"-dc\0".as_ptr());
    for i in 1..argc {
        if let Some(arg) = unsafe { get_arg(argv, i) } {
            new_argv.push(arg.as_ptr());
        }
    }
    gzip(new_argv.len() as i32, new_argv.as_ptr())
}

fn gzip_stream(input_fd: i32, output_fd: i32) -> i32 {
    io::write_all(output_fd, &gzip_bytes(&io::read_all(input_fd)));
    0
}

/// Compress `data` into a whole gzip stream.
pub(super) fn gzip_bytes(data: &[u8]) -> Vec<u8> {
    // Header: magic, deflate, no flags, no mtime, no extra flags, OS unknown
    let mut out = vec![0x1f, 0x8b, 0x08, 0, 0, 0, 0, 0, 0, 0xff];
    deflate_stored(data, &mut out);
    out.extend_from_slice(&crc32(data).to_le_bytes());
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out
}

fn deflate_stored(data: &[u8], out: &mut Vec<u8>) {
    // Stored blocks (no compression): valid DEFLATE but not efficient.
    // Empty input still needs one (final) block.
    let mut offset = 0;
    loop {
        let n = (data.len() - offset).min(65535);
        let last = offset + n == data.len();
        // BFINAL bit, BTYPE=00 (stored), then LEN and NLEN (little-endian)
        out.push(last as u8);
        out.extend_from_slice(&(n as u16).to_le_bytes());
        out.extend_from_slice(&(!(n as u16)).to_le_bytes());
        out.extend_from_slice(&data[offset..offset + n]);
        offset += n;
        if last {
            break;
        }
    }
}

/// Decompress to `output_fd`; a negative fd only tests the data.
fn gunzip_stream(input_fd: i32, output_fd: i32) -> i32 {
    match gunzip_bytes(&io::read_all(input_fd)) {
        Some(d) => {
            if output_fd >= 0 {
                io::write_all(output_fd, &d);
            }
            0
        }
        None => 1,
    }
}

/// Decompress a whole gzip stream; errors go to stderr.
pub(super) fn gunzip_bytes(data: &[u8]) -> Option<Vec<u8>> {
    let r = gunzip_parse(data);
    if let Err(msg) = r {
        io::write_str(2, msg);
    }
    r.ok()
}

fn gunzip_parse(data: &[u8]) -> Result<Vec<u8>, &'static [u8]> {
    const TRUNC: &[u8] = b"gzip: truncated file\n";
    const CRC: &[u8] = b"gunzip: invalid compressed data--crc error\n";
    if data.len() < 10 {
        return Err(b"gzip: truncated header\n");
    }
    if data[0] != 0x1f || data[1] != 0x8b {
        return Err(b"gzip: not gzip format\n");
    }
    if data[2] != 0x08 {
        return Err(b"gzip: unsupported compression method\n");
    }

    // Skip optional fields
    let flags = data[3];
    let mut pos = 10;
    if flags & 0x04 != 0 {
        // FEXTRA
        let x = data.get(pos..pos + 2).ok_or(TRUNC)?;
        pos += 2 + u16::from_le_bytes([x[0], x[1]]) as usize;
    }
    for f in [0x08, 0x10] {
        // FNAME, FCOMMENT: null-terminated strings
        if flags & f != 0 {
            let s = data.get(pos..).ok_or(TRUNC)?;
            pos += s.iter().position(|&b| b == 0).ok_or(TRUNC)? + 1;
        }
    }
    if flags & 0x02 != 0 {
        // FHCRC
        pos += 2;
    }

    // The last 8 bytes are CRC32 (LE) and ISIZE (LE)
    if pos + 8 > data.len() {
        return Err(TRUNC);
    }
    let t = data.len() - 8;
    let out = inflate(&data[pos..t]).map_err(|_| CRC)?;
    let le = |i: usize| u32::from_le_bytes([data[i], data[i + 1], data[i + 2], data[i + 3]]);
    if crc32(&out) != le(t) || out.len() as u32 != le(t + 4) {
        return Err(CRC);
    }
    Ok(out)
}

fn gzip_file(path: &[u8], keep: bool) -> i32 {
    let fd = open_read(path);
    if fd < 0 {
        io::write_str(2, b"gzip: cannot open ");
        io::write_all(2, path);
        io::write_str(2, b"\n");
        return 1;
    }

    // Create output path with .gz extension
    let mut out_path = Vec::new();
    out_path.extend_from_slice(path);
    out_path.extend_from_slice(b".gz\0");

    let out_fd = open_write_create(&out_path, 0o644);
    if out_fd < 0 {
        io::write_str(2, b"gzip: cannot create output\n");
        io::close(fd);
        return 1;
    }

    let result = gzip_stream(fd, out_fd);

    io::close(fd);
    io::close(out_fd);

    if result == 0 && !keep {
        let mut path_z = [0u8; 256];
        let len = path.len().min(255);
        path_z[..len].copy_from_slice(&path[..len]);
        unsafe { libc::unlink(path_z.as_ptr() as *const libc::c_char) };
    }

    result
}

fn gunzip_file(path: &[u8], keep: bool) -> i32 {
    let fd = open_read(path);
    if fd < 0 {
        io::write_str(2, b"gzip: cannot open ");
        io::write_all(2, path);
        io::write_str(2, b"\n");
        return 1;
    }

    // Create output path without .gz extension
    let mut out_path = Vec::new();
    if path.ends_with(b".gz") {
        out_path.extend_from_slice(&path[..path.len() - 3]);
    } else {
        out_path.extend_from_slice(path);
        out_path.extend_from_slice(b".out");
    }
    out_path.push(0);

    let out_fd = open_write_create(&out_path, 0o644);
    if out_fd < 0 {
        io::write_str(2, b"gzip: cannot create output\n");
        io::close(fd);
        return 1;
    }

    let result = gunzip_stream(fd, out_fd);

    io::close(fd);
    io::close(out_fd);

    if result == 0 && !keep {
        let mut path_z = [0u8; 256];
        let len = path.len().min(255);
        path_z[..len].copy_from_slice(&path[..len]);
        unsafe { libc::unlink(path_z.as_ptr() as *const libc::c_char) };
    }

    result
}

// DEFLATE decompression (inflate)
//
// Returns `Err(())` on any malformed input (invalid block type, truncated
// bitstream, invalid Huffman code, or an out-of-range back-reference) instead
// of silently truncating the output, so callers can detect corrupt archives.
pub fn inflate(data: &[u8]) -> Result<Vec<u8>, ()> {
    let mut output = Vec::new();
    let mut bit_pos = 0usize;

    fn get_bits(data: &[u8], bit_pos: &mut usize, count: usize) -> Option<u32> {
        let mut result = 0u32;
        for i in 0..count {
            let byte_idx = *bit_pos / 8;
            if byte_idx >= data.len() {
                return None;
            }
            let bit_idx = *bit_pos % 8;
            if data[byte_idx] & (1 << bit_idx) != 0 {
                result |= 1 << i;
            }
            *bit_pos += 1;
        }
        Some(result)
    }

    loop {
        let bfinal = get_bits(data, &mut bit_pos, 1).ok_or(())?;
        let btype = get_bits(data, &mut bit_pos, 2).ok_or(())?;

        match btype {
            0 => {
                // Stored block
                bit_pos = (bit_pos + 7) & !7;
                let len = get_bits(data, &mut bit_pos, 16).ok_or(())? as u16;
                let nlen = get_bits(data, &mut bit_pos, 16).ok_or(())? as u16;
                if nlen != !len {
                    return Err(());
                }
                let len = len as usize;

                let byte_pos = bit_pos / 8;
                if byte_pos + len > data.len() {
                    return Err(());
                }
                output.extend_from_slice(&data[byte_pos..byte_pos + len]);
                bit_pos += len * 8;
            }
            1 => {
                // Fixed Huffman
                inflate_fixed_huffman(data, &mut bit_pos, &mut output)?;
            }
            2 => {
                // Dynamic Huffman
                inflate_dynamic_huffman(data, &mut bit_pos, &mut output)?;
            }
            _ => {
                // BTYPE 3 is reserved/invalid
                return Err(());
            }
        }

        if bfinal != 0 {
            break;
        }
    }

    Ok(output)
}

fn inflate_fixed_huffman(data: &[u8], bit_pos: &mut usize, output: &mut Vec<u8>) -> Result<(), ()> {
    fn get_bits(data: &[u8], bit_pos: &mut usize, count: usize) -> Option<u32> {
        let mut result = 0u32;
        for i in 0..count {
            let byte_idx = *bit_pos / 8;
            if byte_idx >= data.len() {
                return None;
            }
            let bit_idx = *bit_pos % 8;
            if data[byte_idx] & (1 << bit_idx) != 0 {
                result |= 1 << i;
            }
            *bit_pos += 1;
        }
        Some(result)
    }

    fn get_bits_rev(data: &[u8], bit_pos: &mut usize, count: usize) -> Option<u32> {
        let mut result = 0u32;
        for _ in 0..count {
            result <<= 1;
            let byte_idx = *bit_pos / 8;
            if byte_idx >= data.len() {
                return None;
            }
            let bit_idx = *bit_pos % 8;
            if data[byte_idx] & (1 << bit_idx) != 0 {
                result |= 1;
            }
            *bit_pos += 1;
        }
        Some(result)
    }

    let length_bases: [u16; 29] = [
        3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115,
        131, 163, 195, 227, 258,
    ];
    let length_extra: [u8; 29] = [
        0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
    ];
    let dist_bases: [u16; 30] = [
        1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
        2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
    ];
    let dist_extra: [u8; 30] = [
        0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12,
        13, 13,
    ];

    loop {
        let mut code = get_bits_rev(data, bit_pos, 7).ok_or(())?;

        let symbol = if code <= 0b0010111 {
            code + 256
        } else {
            code = (code << 1) | get_bits_rev(data, bit_pos, 1).ok_or(())?;
            if code <= 0b10111111 {
                code - 0b00110000
            } else if code <= 0b11000111 {
                code - 0b11000000 + 280
            } else {
                code = (code << 1) | get_bits_rev(data, bit_pos, 1).ok_or(())?;
                code - 0b110010000 + 144
            }
        };

        if symbol < 256 {
            output.push(symbol as u8);
        } else if symbol == 256 {
            break;
        } else {
            let length_idx = (symbol - 257) as usize;
            if length_idx >= 29 {
                return Err(());
            }
            let length = length_bases[length_idx] as usize
                + get_bits(data, bit_pos, length_extra[length_idx] as usize).ok_or(())? as usize;

            let dist_code = get_bits_rev(data, bit_pos, 5).ok_or(())? as usize;
            if dist_code >= 30 {
                return Err(());
            }
            let distance = dist_bases[dist_code] as usize
                + get_bits(data, bit_pos, dist_extra[dist_code] as usize).ok_or(())? as usize;

            if distance == 0 || distance > output.len() {
                return Err(());
            }
            let start = output.len() - distance;
            for i in 0..length {
                let idx = start + (i % distance);
                output.push(output[idx]);
            }
        }
    }

    Ok(())
}

fn inflate_dynamic_huffman(
    data: &[u8],
    bit_pos: &mut usize,
    output: &mut Vec<u8>,
) -> Result<(), ()> {
    fn get_bits(data: &[u8], bit_pos: &mut usize, count: usize) -> Option<u32> {
        let mut result = 0u32;
        for i in 0..count {
            let byte_idx = *bit_pos / 8;
            if byte_idx >= data.len() {
                return None;
            }
            let bit_idx = *bit_pos % 8;
            if data[byte_idx] & (1 << bit_idx) != 0 {
                result |= 1 << i;
            }
            *bit_pos += 1;
        }
        Some(result)
    }

    let hlit = get_bits(data, bit_pos, 5).ok_or(())? as usize + 257;
    let hdist = get_bits(data, bit_pos, 5).ok_or(())? as usize + 1;
    let hclen = get_bits(data, bit_pos, 4).ok_or(())? as usize + 4;

    let order: [usize; 19] = [
        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
    ];
    let mut code_length_lengths = [0u8; 19];
    for i in 0..hclen {
        code_length_lengths[order[i]] = get_bits(data, bit_pos, 3).ok_or(())? as u8;
    }

    let code_length_tree = build_huffman_tree(&code_length_lengths);

    let mut lengths = vec![0u8; hlit + hdist];
    let mut i = 0;
    while i < hlit + hdist {
        let sym = decode_huffman(data, bit_pos, &code_length_tree).ok_or(())?;
        match sym {
            0..=15 => {
                lengths[i] = sym as u8;
                i += 1;
            }
            16 => {
                let repeat = get_bits(data, bit_pos, 2).ok_or(())? as usize + 3;
                let val = if i > 0 { lengths[i - 1] } else { 0 };
                for _ in 0..repeat {
                    if i >= lengths.len() {
                        return Err(());
                    }
                    lengths[i] = val;
                    i += 1;
                }
            }
            17 => {
                let repeat = get_bits(data, bit_pos, 3).ok_or(())? as usize + 3;
                for _ in 0..repeat {
                    if i >= lengths.len() {
                        return Err(());
                    }
                    lengths[i] = 0;
                    i += 1;
                }
            }
            18 => {
                let repeat = get_bits(data, bit_pos, 7).ok_or(())? as usize + 11;
                for _ in 0..repeat {
                    if i >= lengths.len() {
                        return Err(());
                    }
                    lengths[i] = 0;
                    i += 1;
                }
            }
            _ => return Err(()),
        }
    }

    let lit_tree = build_huffman_tree(&lengths[..hlit]);
    let dist_tree = build_huffman_tree(&lengths[hlit..]);

    let length_bases: [u16; 29] = [
        3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115,
        131, 163, 195, 227, 258,
    ];
    let length_extra: [u8; 29] = [
        0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
    ];
    let dist_bases: [u16; 30] = [
        1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
        2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
    ];
    let dist_extra: [u8; 30] = [
        0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12,
        13, 13,
    ];

    loop {
        let symbol = decode_huffman(data, bit_pos, &lit_tree).ok_or(())?;

        if symbol < 256 {
            output.push(symbol as u8);
        } else if symbol == 256 {
            break;
        } else {
            let length_idx = (symbol - 257) as usize;
            if length_idx >= 29 {
                return Err(());
            }
            let length = length_bases[length_idx] as usize
                + get_bits(data, bit_pos, length_extra[length_idx] as usize).ok_or(())? as usize;

            let dist_code = decode_huffman(data, bit_pos, &dist_tree).ok_or(())? as usize;
            if dist_code >= 30 {
                return Err(());
            }
            let distance = dist_bases[dist_code] as usize
                + get_bits(data, bit_pos, dist_extra[dist_code] as usize).ok_or(())? as usize;

            if distance == 0 || distance > output.len() {
                return Err(());
            }
            let start = output.len() - distance;
            for i in 0..length {
                let idx = start + (i % distance);
                output.push(output[idx]);
            }
        }
    }

    Ok(())
}

struct HuffmanTree {
    codes: Vec<(u16, u8, u16)>,
    max_bits: u8,
}

fn build_huffman_tree(lengths: &[u8]) -> HuffmanTree {
    let max_bits = *lengths.iter().max().unwrap_or(&0);
    if max_bits == 0 {
        return HuffmanTree {
            codes: Vec::new(),
            max_bits: 0,
        };
    }

    let mut bl_count = vec![0u16; max_bits as usize + 1];
    for &len in lengths {
        if len > 0 {
            bl_count[len as usize] += 1;
        }
    }

    let mut next_code = vec![0u16; max_bits as usize + 1];
    let mut code = 0u16;
    for bits in 1..=max_bits as usize {
        code = (code + bl_count[bits - 1]) << 1;
        next_code[bits] = code;
    }

    let mut codes = Vec::new();
    for (symbol, &len) in lengths.iter().enumerate() {
        if len > 0 {
            let c = next_code[len as usize];
            next_code[len as usize] += 1;
            codes.push((c, len, symbol as u16));
        }
    }

    HuffmanTree { codes, max_bits }
}

fn decode_huffman(data: &[u8], bit_pos: &mut usize, tree: &HuffmanTree) -> Option<u16> {
    if tree.codes.is_empty() {
        return None;
    }

    let mut code = 0u16;
    for len in 1..=tree.max_bits {
        let byte_idx = *bit_pos / 8;
        if byte_idx >= data.len() {
            return None;
        }
        let bit_idx = *bit_pos % 8;
        code <<= 1;
        if data[byte_idx] & (1 << bit_idx) != 0 {
            code |= 1;
        }
        *bit_pos += 1;

        for &(c, l, sym) in &tree.codes {
            if l == len && c == code {
                return Some(sym);
            }
        }
    }

    None
}

pub fn crc32(data: &[u8]) -> u32 {
    static CRC_TABLE: [u32; 256] = {
        let mut table = [0u32; 256];
        let mut i = 0;
        while i < 256 {
            let mut c = i as u32;
            let mut j = 0;
            while j < 8 {
                if c & 1 != 0 {
                    c = 0xedb88320 ^ (c >> 1);
                } else {
                    c >>= 1;
                }
                j += 1;
            }
            table[i] = c;
            i += 1;
        }
        table
    };

    let mut crc = 0xffffffff_u32;
    for &b in data {
        crc = CRC_TABLE[((crc ^ b as u32) & 0xff) as usize] ^ (crc >> 8);
    }
    !crc
}

#[cfg(test)]
mod tests {
    extern crate std;

    use std::process::Command;

    use crate::test_utils::test_helpers::get_armybox_path;

    #[test]
    fn test_gzip_not_gzip_format() {
        let armybox = get_armybox_path();
        if !armybox.exists() {
            return;
        }

        use std::io::Write;
        use std::process::Stdio;

        let mut child = Command::new(&armybox)
            .args(["gzip", "-d"])
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();

        {
            let stdin = child.stdin.as_mut().unwrap();
            stdin.write_all(b"not gzip data").unwrap();
        }

        let output = child.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(1));
        let stderr = std::string::String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("not gzip format") || stderr.contains("truncated"));
    }

    #[test]
    fn test_gunzip_alias() {
        let armybox = get_armybox_path();
        if !armybox.exists() {
            return;
        }

        // gunzip should work like gzip -d
        use std::io::Write;
        use std::process::Stdio;

        let mut child = Command::new(&armybox)
            .args(["gunzip"])
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();

        {
            let stdin = child.stdin.as_mut().unwrap();
            stdin.write_all(b"invalid").unwrap();
        }

        let output = child.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(1));
    }

    #[test]
    fn test_zcat_alias() {
        let armybox = get_armybox_path();
        if !armybox.exists() {
            return;
        }

        use std::io::Write;
        use std::process::Stdio;

        let mut child = Command::new(&armybox)
            .args(["zcat"])
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();

        {
            let stdin = child.stdin.as_mut().unwrap();
            stdin.write_all(b"invalid").unwrap();
        }

        let output = child.wait_with_output().unwrap();
        assert_eq!(output.status.code(), Some(1));
    }
}
