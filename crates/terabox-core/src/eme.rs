//! EME（ECB-Mix-ECB）。rclone crypt のファイル名暗号化に使う。

use aes::cipher::{BlockDecrypt, BlockEncrypt, KeyInit};
use aes::Aes256;

pub const BLOCK: usize = 16;

/// rclone は 2048 バイト = 128 ブロックまで。
pub const MAX_BLOCKS: usize = 16 * 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Encrypt,
    Decrypt,
}

fn mult_by_two(input: &[u8; BLOCK]) -> [u8; BLOCK] {
    let mut out = [0u8; BLOCK];
    out[0] = input[0].wrapping_mul(2);
    // `in[15] >= 128` なら 135 を xor する（分岐を避けて定数時間にする）。
    let high_bit = input[BLOCK - 1] >> 7;
    out[0] ^= 135 & high_bit.wrapping_neg();
    for j in 1..BLOCK {
        out[j] = input[j].wrapping_mul(2);
        out[j] = out[j].wrapping_add(input[j - 1] >> 7);
    }
    out
}

fn tabulate_l(cipher: &Aes256, m: usize) -> Vec<[u8; BLOCK]> {
    let zero = [0u8; BLOCK];
    let mut li = zero;
    cipher.encrypt_block((&mut li).into());

    let mut table = Vec::with_capacity(m);
    for _ in 0..m {
        li = mult_by_two(&li);
        table.push(li);
    }
    table
}

fn aes_block(cipher: &Aes256, input: &[u8; BLOCK], direction: Direction) -> [u8; BLOCK] {
    let mut block = *input;
    match direction {
        Direction::Encrypt => cipher.encrypt_block((&mut block).into()),
        Direction::Decrypt => cipher.decrypt_block((&mut block).into()),
    }
    block
}

fn xor(a: &[u8; BLOCK], b: &[u8; BLOCK]) -> [u8; BLOCK] {
    let mut out = [0u8; BLOCK];
    for i in 0..BLOCK {
        out[i] = a[i] ^ b[i];
    }
    out
}

/// `data` は 16 バイトの倍数で 16..=2048 バイト。長さが不正なら `None`（パニックしない）。
pub fn transform(
    key: &[u8; 32],
    tweak: &[u8; BLOCK],
    data: &[u8],
    direction: Direction,
) -> Option<Vec<u8>> {
    if data.len() % BLOCK != 0 {
        return None;
    }
    let m = data.len() / BLOCK;
    if m == 0 || m > MAX_BLOCKS {
        return None;
    }

    let cipher = Aes256::new(key.into());
    let table = tabulate_l(&cipher, m);

    let mut c = vec![0u8; data.len()];
    for j in 0..m {
        let pj: [u8; BLOCK] = data[j * BLOCK..(j + 1) * BLOCK].try_into().ok()?;
        let ppj = xor(&pj, &table[j]);
        let pppj = aes_block(&cipher, &ppj, direction);
        c[j * BLOCK..(j + 1) * BLOCK].copy_from_slice(&pppj);
    }

    let first: [u8; BLOCK] = c[0..BLOCK].try_into().ok()?;
    let mut mp = xor(&first, tweak);
    for j in 1..m {
        let block: [u8; BLOCK] = c[j * BLOCK..(j + 1) * BLOCK].try_into().ok()?;
        mp = xor(&mp, &block);
    }

    let mc = aes_block(&cipher, &mp, direction);
    let mut m_val = xor(&mp, &mc);

    for j in 1..m {
        m_val = mult_by_two(&m_val);
        let ppp: [u8; BLOCK] = c[j * BLOCK..(j + 1) * BLOCK].try_into().ok()?;
        let ccc = xor(&ppp, &m_val);
        c[j * BLOCK..(j + 1) * BLOCK].copy_from_slice(&ccc);
    }

    let mut ccc1 = xor(&mc, tweak);
    for j in 1..m {
        let block: [u8; BLOCK] = c[j * BLOCK..(j + 1) * BLOCK].try_into().ok()?;
        ccc1 = xor(&ccc1, &block);
    }
    c[0..BLOCK].copy_from_slice(&ccc1);

    for j in 0..m {
        let block: [u8; BLOCK] = c[j * BLOCK..(j + 1) * BLOCK].try_into().ok()?;
        let cc = aes_block(&cipher, &block, direction);
        let out = xor(&cc, &table[j]);
        c[j * BLOCK..(j + 1) * BLOCK].copy_from_slice(&out);
    }

    Some(c)
}

