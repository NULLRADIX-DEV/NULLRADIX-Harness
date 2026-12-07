//! Looks through the output of a run for lines with every word of a search.

use std::fs::File;
use std::io::{self, BufReader};

use async_trait::async_trait;
use nullradix_app::AppError;
use nullradix_app::search_logs::{LineHit, LogEnd, LogRead, LogScan, RunLogReader};
use nullradix_domain::TextMatcher;

use crate::local::LocalRunner;
use crate::protocol::{RunFiles, next_output_line, open_output_after};

/// Lines between two looks at the clock.
const CLOCK_EVERY: u32 = 64;
/// Bytes of lines between two looks at the clock, for runs with long lines.
const CLOCK_BYTES: u64 = 1024 * 1024;
/// A record longer than this is none a supervisor wrote.
const RECORD_MAX: u64 = 2 * 1024 * 1024;

/// Reads lines after `scan.after` until a budget ends; a fault ends the read of the run.
fn scan_run(files: &RunFiles, scan: &LogScan) -> LogRead {
    let mut read = LogRead {
        hits: Vec::new(),
        bytes: 0,
        last_seq: scan.after.max(0),
        end: LogEnd::Finished,
    };
    match open_output_after(files, scan.after) {
        Ok(Some(mut reader)) => {
            if scan_lines(&mut reader, scan, &mut read).is_err() {
                read.end = LogEnd::Unreadable;
            }
        }
        Ok(None) => read.end = LogEnd::Gone,
        Err(_) => read.end = LogEnd::Unreadable,
    }
    read
}

fn scan_lines(reader: &mut BufReader<File>, scan: &LogScan, read: &mut LogRead) -> io::Result<()> {
    let matcher = TextMatcher::new(&scan.query);
    let mut buffer = Vec::new();
    let (mut lines_since, mut bytes_since) = (0_u32, 0_u64);
    loop {
        if read.bytes >= scan.bytes {
            read.end = LogEnd::Bytes;
            return Ok(());
        }
        let next = next_output_line(reader, &mut buffer, RECORD_MAX);
        let size = buffer.len() as u64;
        let line = match next {
            Ok(Some(line)) => line,
            // a torn or overlong record was read all the same
            other => {
                read.bytes = read.bytes.saturating_add(size);
                return other.map(|_| ());
            }
        };
        // a file without an index starts at its first line; the lines up to `after` cost no
        // budget and skip the clock, since a stop there would hand back the same cursor again
        if line.seq <= scan.after {
            continue;
        }
        read.bytes = read.bytes.saturating_add(size);
        read.last_seq = line.seq;
        if let Some(snippet) = matcher.snippet_of(&line.text) {
            read.hits.push(LineHit {
                seq: line.seq,
                at: line.at,
                snippet,
            });
            if read.hits.len() >= scan.hits {
                read.end = LogEnd::Hits;
                return Ok(());
            }
        }
        lines_since += 1;
        bytes_since = bytes_since.saturating_add(size);
        if lines_since >= CLOCK_EVERY || bytes_since >= CLOCK_BYTES {
            (lines_since, bytes_since) = (0, 0);
            if (scan.stop)() {
                read.end = LogEnd::Stopped;
                return Ok(());
            }
        }
    }
}

#[async_trait]
impl RunLogReader for LocalRunner {
    async fn scan(&self, scan: LogScan) -> Result<LogRead, AppError> {
        let files = self.files(scan.run);
        tokio::task::spawn_blocking(move || scan_run(&files, &scan))
            .await
            .map_err(AppError::internal)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests fail loudly")]

    use std::fs::{self, File};
    use std::io::Write;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};

    use nullradix_domain::{Id, MATCH_END, MATCH_START, SearchQuery, Timestamp};
    use uuid::Uuid;

    use super::*;
    use crate::protocol::OutputRecord;

    /// A piece written to the output: text, whether it goes on, and when it was read.
    struct Piece(String, bool, Option<i64>);

    fn piece(text: &str) -> Piece {
        Piece(text.to_owned(), false, None)
    }

    /// Writes output and index the way the supervisor does; returns the bytes of each record.
    fn write(files: &RunFiles, pieces: &[Piece]) -> Vec<u64> {
        let mut output = File::create(files.output()).unwrap();
        let mut index = File::create(files.index()).unwrap();
        let (mut offset, mut sizes) = (0_u64, Vec::new());
        for (seq, Piece(text, continues, at)) in (1..).zip(pieces) {
            let mut line = serde_json::to_vec(&OutputRecord {
                seq,
                stream: String::from("stdout"),
                text: text.clone(),
                continues: *continues,
                at: *at,
            })
            .unwrap();
            line.push(b'\n');
            output.write_all(&line).unwrap();
            index.write_all(&offset.to_le_bytes()).unwrap();
            sizes.push(line.len() as u64);
            offset += line.len() as u64;
        }
        sizes
    }

    fn request(words: &str) -> LogScan {
        LogScan {
            run: Id::from_uuid(Uuid::from_u128(1)),
            query: SearchQuery::parse(words).unwrap(),
            after: 0,
            hits: usize::MAX,
            bytes: u64::MAX,
            stop: Arc::new(|| false),
        }
    }

    fn seqs(read: &LogRead) -> Vec<i64> {
        read.hits.iter().map(|hit| hit.seq).collect()
    }

    fn files() -> (tempfile::TempDir, RunFiles) {
        let dir = tempfile::tempdir().unwrap();
        let files = RunFiles::at(dir.path());
        (dir, files)
    }

    #[test]
    fn lines_with_every_word_are_hits_with_their_sequence_number_time_and_marks() {
        let (_dir, files) = files();
        write(
            &files,
            &[
                piece("harbour only"),
                Piece(
                    String::from("the Gate of the HARBOUR"),
                    false,
                    Some(1_764_000_000_123),
                ),
                piece("gate only"),
            ],
        );
        let read = scan_run(&files, &request("harbour gate"));
        assert_eq!(read.end, LogEnd::Finished);
        assert_eq!(read.last_seq, 3);
        assert_eq!(read.hits.len(), 1);
        let hit = &read.hits[0];
        assert_eq!(hit.seq, 2);
        assert_eq!(hit.at, Some(Timestamp::from_millis(1_764_000_000_123)));
        assert_eq!(
            hit.snippet,
            format!("the {MATCH_START}Gate{MATCH_END} of the {MATCH_START}HARBOUR{MATCH_END}")
        );
    }

    #[test]
    fn the_pieces_of_a_split_line_are_matched_one_by_one() {
        let (_dir, files) = files();
        write(
            &files,
            &[
                Piece(String::from("first half harbour "), true, None),
                Piece(String::from("second half gate"), false, None),
                Piece(String::from("whole harbour gate"), false, None),
            ],
        );
        assert_eq!(seqs(&scan_run(&files, &request("harbour gate"))), [3]);
        assert_eq!(seqs(&scan_run(&files, &request("harbour"))), [1, 3]);
    }

    #[test]
    fn a_missing_folder_or_output_file_is_gone_and_a_fault_keeps_the_hits_before_it() {
        let (dir, files) = files();
        let gone = RunFiles::at(&dir.path().join("nothing"));
        assert_eq!(scan_run(&gone, &request("x")).end, LogEnd::Gone);
        assert_eq!(scan_run(&files, &request("x")).end, LogEnd::Gone);
        write(&files, &[piece("a hit"), piece("b")]);
        let mut output = File::options().append(true).open(files.output()).unwrap();
        output.write_all(b"not json\n").unwrap();
        output
            .write_all(b"{\"seq\":4,\"stream\":\"stdout\",\"text\":\"a hit\"}\n")
            .unwrap();
        let read = scan_run(&files, &request("hit"));
        assert_eq!(read.end, LogEnd::Unreadable);
        assert_eq!(seqs(&read), [1]);
        assert_eq!(read.last_seq, 2);
    }

    #[test]
    fn a_line_still_being_written_is_left_alone() {
        let (_dir, files) = files();
        write(&files, &[piece("a hit")]);
        let mut output = File::options().append(true).open(files.output()).unwrap();
        output
            .write_all(br#"{"seq":2,"stream":"stdout","text":"a hit"#)
            .unwrap();
        let read = scan_run(&files, &request("hit"));
        assert_eq!((read.end, seqs(&read)), (LogEnd::Finished, vec![1]));
    }

    #[test]
    fn a_record_longer_than_any_supervisor_writes_makes_the_run_unreadable() {
        let (_dir, files) = files();
        write(&files, &[piece("a hit")]);
        let mut output = File::options().append(true).open(files.output()).unwrap();
        let long = "x".repeat(usize::try_from(RECORD_MAX).unwrap() + 10);
        output.write_all(long.as_bytes()).unwrap();
        let read = scan_run(&files, &request("hit"));
        assert_eq!((read.end, seqs(&read)), (LogEnd::Unreadable, vec![1]));
    }

    #[test]
    fn the_hit_limit_stops_at_the_hit_and_a_second_read_goes_on_after_it() {
        let (_dir, files) = files();
        let pieces: Vec<Piece> = (1..=7)
            .map(|n| piece(if n % 2 == 1 { "hit" } else { "miss" }))
            .collect();
        write(&files, &pieces);
        let mut first = request("hit");
        first.hits = 2;
        let read = scan_run(&files, &first);
        assert_eq!(
            (read.end, seqs(&read), read.last_seq),
            (LogEnd::Hits, vec![1, 3], 3)
        );
        let mut second = request("hit");
        second.after = read.last_seq;
        let rest = scan_run(&files, &second);
        assert_eq!((rest.end, seqs(&rest)), (LogEnd::Finished, vec![5, 7]));
        second.after = 7;
        let none = scan_run(&files, &second);
        assert_eq!(
            (none.end, none.hits.len(), none.last_seq),
            (LogEnd::Finished, 0, 7)
        );
    }

    #[test]
    fn the_byte_budget_stops_after_the_line_that_reaches_it_and_a_second_read_goes_on() {
        let (_dir, files) = files();
        let pieces: Vec<Piece> = (0..6).map(|_| piece("hit hit hit")).collect();
        let sizes = write(&files, &pieces);
        let mut first = request("hit");
        first.bytes = sizes[0] + sizes[1];
        let read = scan_run(&files, &first);
        assert_eq!((read.end, seqs(&read)), (LogEnd::Bytes, vec![1, 2]));
        assert_eq!((read.bytes, read.last_seq), (sizes[0] + sizes[1], 2));
        // one byte less still takes the whole second line
        first.bytes = sizes[0] + sizes[1] - 1;
        let read = scan_run(&files, &first);
        assert_eq!(
            (read.end, read.bytes, seqs(&read)),
            (LogEnd::Bytes, sizes[0] + sizes[1], vec![1, 2])
        );
        let mut second = request("hit");
        second.after = 2;
        assert_eq!(seqs(&scan_run(&files, &second)), [3, 4, 5, 6]);
        // a budget the whole file fits in is no stop
        first.bytes = sizes.iter().sum::<u64>() + 1;
        assert_eq!(scan_run(&files, &first).end, LogEnd::Finished);
    }

    #[test]
    fn the_clock_is_looked_at_every_so_many_lines_and_ends_the_read_when_the_time_is_up() {
        let (_dir, files) = files();
        let pieces: Vec<Piece> = (0..200).map(|_| piece("hit")).collect();
        write(&files, &pieces);
        let looks = Arc::new(AtomicU32::new(0));
        let mut scan = request("hit");
        let counter = Arc::clone(&looks);
        scan.stop = Arc::new(move || counter.fetch_add(1, Ordering::SeqCst) >= 1);
        let read = scan_run(&files, &scan);
        // the first look says go on, the second says stop, 64 lines apart
        assert_eq!(
            (read.end, read.hits.len(), read.last_seq),
            (LogEnd::Stopped, 128, 128)
        );
        assert_eq!(looks.load(Ordering::SeqCst), 2);
        let mut rest = request("hit");
        rest.after = read.last_seq;
        assert_eq!(scan_run(&files, &rest).hits.len(), 72);
    }

    #[test]
    fn a_run_without_an_index_is_read_from_its_start_and_skipped_up_to_the_cursor() {
        let (_dir, files) = files();
        write(&files, &[piece("hit"), piece("hit"), piece("hit")]);
        fs::remove_file(files.index()).unwrap();
        assert_eq!(seqs(&scan_run(&files, &request("hit"))), [1, 2, 3]);
        let mut second = request("hit");
        second.after = 1;
        let read = scan_run(&files, &second);
        assert_eq!(
            (read.end, seqs(&read), read.last_seq),
            (LogEnd::Finished, vec![2, 3], 3)
        );
        // the skipped line costs no budget, so a small one still reaches the next line
        let sizes = write(&files, &[piece("hit"), piece("hit"), piece("hit")]);
        fs::remove_file(files.index()).unwrap();
        second.bytes = 1;
        let read = scan_run(&files, &second);
        assert_eq!(
            (read.end, seqs(&read), read.bytes),
            (LogEnd::Bytes, vec![2], sizes[1])
        );
        second.after = 3;
        let none = scan_run(&files, &second);
        assert_eq!(
            (none.end, none.hits.len(), none.last_seq),
            (LogEnd::Finished, 0, 3)
        );
    }

    #[test]
    fn the_clock_is_also_looked_at_after_a_megabyte_of_lines() {
        let (_dir, files) = files();
        let big = format!("hit {}", "x".repeat(1024 * 1024));
        write(&files, &(0..5).map(|_| piece(&big)).collect::<Vec<_>>());
        let looks = Arc::new(AtomicU32::new(0));
        let mut scan = request("hit");
        let counter = Arc::clone(&looks);
        scan.stop = Arc::new(move || {
            counter.fetch_add(1, Ordering::SeqCst);
            true
        });
        let read = scan_run(&files, &scan);
        // five lines are far below 64, yet the first megabyte asks for the time
        assert_eq!(
            (read.end, read.last_seq, looks.load(Ordering::SeqCst)),
            (LogEnd::Stopped, 1, 1)
        );
    }

    #[test]
    fn the_bytes_of_a_torn_line_and_of_an_overlong_record_are_counted() {
        let (_dir, files) = files();
        let sizes = write(&files, &[piece("a hit")]);
        let mut output = File::options().append(true).open(files.output()).unwrap();
        let torn = br#"{"seq":2,"stream":"std"#;
        output.write_all(torn).unwrap();
        let read = scan_run(&files, &request("hit"));
        assert_eq!(read.end, LogEnd::Finished);
        assert_eq!(read.bytes, sizes[0] + torn.len() as u64);
        let long = "x".repeat(usize::try_from(RECORD_MAX).unwrap() + 10);
        output.write_all(long.as_bytes()).unwrap();
        let read = scan_run(&files, &request("hit"));
        assert_eq!(read.end, LogEnd::Unreadable);
        assert_eq!(read.bytes, sizes[0] + RECORD_MAX);
    }
}
