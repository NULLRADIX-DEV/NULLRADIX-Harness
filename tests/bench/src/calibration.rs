use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::thread;

use anyhow::Result;

const NUMBERS: usize = 200_000;
const FILES: usize = 40;
const FILE_BYTES: usize = 32 * 1024;
const PINGS: usize = 400;

/// CPU, file and loopback work of a fixed size that runs none of our code.
pub fn calibration_workload(dir: &Path) -> Result<u64> {
    Ok(sorted(NUMBERS) ^ files(dir)? ^ pings()?)
}

fn sorted(count: usize) -> u64 {
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let mut numbers: Vec<u64> = (0..count)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        })
        .collect();
    numbers.sort_unstable();
    numbers
        .iter()
        .fold(0, |sum, number| sum.rotate_left(5) ^ number)
}

fn files(dir: &Path) -> Result<u64> {
    let block = vec![0xA5_u8; FILE_BYTES];
    let mut sum = 0;
    for number in 0..FILES {
        let path = dir.join(format!("calibration-{number}.bin"));
        fs::write(&path, &block)?;
        sum += fs::read(&path)?
            .iter()
            .map(|byte| u64::from(*byte))
            .sum::<u64>();
        fs::remove_file(&path)?;
    }
    Ok(sum)
}

fn pings() -> Result<u64> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let address = listener.local_addr()?;
    let echo = thread::spawn(move || -> std::io::Result<()> {
        let (mut peer, _) = listener.accept()?;
        peer.set_nodelay(true)?;
        let mut byte = [0_u8; 1];
        for _ in 0..PINGS {
            peer.read_exact(&mut byte)?;
            peer.write_all(&byte)?;
        }
        Ok(())
    });
    let mut client = TcpStream::connect(address)?;
    client.set_nodelay(true)?;
    let mut byte = [7_u8; 1];
    for _ in 0..PINGS {
        client.write_all(&byte)?;
        client.read_exact(&mut byte)?;
    }
    echo.join()
        .map_err(|_| anyhow::anyhow!("the echo thread panicked"))??;
    Ok(u64::from(byte[0]))
}
