//! Compare armybox with BusyBox on the most used options of common applets.
//!
//! Runs only when BUSYBOX names a BusyBox binary; otherwise each test
//! passes at once. Example (Windows, busybox-w32):
//!
//! ```text
//! $env:BUSYBOX = "D:\app\busybox"
//! cargo test --release --no-default-features --features windows --test busybox_compat
//! ```
//!
//! A case is a short command line. Both tools run it in a fresh copy of the
//! same files; the test compares stdout, the exit code and the files left
//! behind. Syntax: words, '...' quotes, `|` pipes, `;` sequences, `<file`
//! stdin and `>file` stdout. Every command of a case runs with the tool
//! under test.
//!
//! A case that starts with `? ` is a known difference: the test prints it
//! but does not fail. Most are armybox gaps (missing options, stub
//! applets); some are busybox-w32 quirks where armybox follows POSIX or
//! GNU (Unicode in grep/sed, `paste` without the last newline, the MSVCRT
//! `%e` exponent, `diff` unified by default). When a known case starts to
//! match, the test fails: remove its mark.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// [armybox, busybox], or None when BUSYBOX is not set.
fn tools() -> Option<[PathBuf; 2]> {
    let bb = std::env::var_os("BUSYBOX")?;
    Some([
        PathBuf::from(env!("CARGO_BIN_EXE_armybox")),
        PathBuf::from(bb),
    ])
}

const A_TXT: &str =
    "apple 3\nBanana 10\ncherry 2\napple 3\n\ndate 7\nelderberry 1\nfig 22\n  grape 5\nBanana 10\n";

const FILES: &[(&str, &str)] = &[
    ("a.txt", A_TXT),
    ("nums.txt", "10\n-3\n2.5\n100\n7\n0\n-10\n7\n"),
    (
        "csv.txt",
        "name,age,city\nann,31,Kyiv\nbob,25,Lviv\ncid,47,Odesa\n",
    ),
    ("tabs.txt", "a\tb\tc\n\tindented\nno tabs here\n"),
    ("uni.txt", "Привіт світ\nÉcole\nnaïve café\n日本語\n"),
    ("words.txt", "one two three\nfour  five\n\nsix\n"),
    ("s1.txt", "a\nb\nc\nd\n"),
    ("s2.txt", "b\nc\ne\n"),
    ("pairs.txt", "a b\nb c\na c\n"),
    ("nonl.txt", "no newline at end"),
    ("d/x.txt", "x\n"),
    ("d/.hidden", "h\n"),
    ("d/sub/y.log", "yy\n"),
    ("d/sub/z.txt", "z\n"),
];

fn fixture() -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    for (name, body) in FILES {
        let p = t.path().join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, body).unwrap();
    }
    std::fs::create_dir(t.path().join("e")).unwrap();
    t
}

/// Split a command line into (word, quoted) pairs.
fn words(s: &str) -> Vec<(String, bool)> {
    let (mut out, mut cur) = (Vec::new(), String::new());
    let (mut quoted, mut inq, mut has) = (false, false, false);
    for c in s.chars() {
        if inq {
            if c == '\'' {
                inq = false;
            } else {
                cur.push(c);
            }
            continue;
        }
        match c {
            '\'' => (inq, quoted, has) = (true, true, true),
            ' ' if has => {
                out.push((std::mem::take(&mut cur), quoted));
                (quoted, has) = (false, false);
            }
            ' ' => {}
            _ => {
                cur.push(c);
                has = true;
            }
        }
    }
    if has {
        out.push((cur, quoted));
    }
    out
}

/// Run one command (args[0] is the applet) with `input` on stdin.
fn exec(tool: &Path, dir: &Path, args: &[String], input: Vec<u8>) -> (i32, Vec<u8>) {
    let mut child = Command::new(tool)
        .args(args)
        .current_dir(dir)
        .env("BB_GLOBBING", "0") // busybox-w32 would expand '*' itself
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(&input);
    });
    let o = child.wait_with_output().unwrap();
    let _ = writer.join();
    (o.status.code().unwrap_or(-1), o.stdout)
}

/// The files under `dir`: path and content (archives by name only).
fn snapshot(dir: &Path) -> String {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
        let mut entries: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        entries.sort();
        for p in entries {
            let rel = p
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            if p.is_dir() {
                out.push(format!("{rel}/"));
                walk(root, &p, out);
            } else if [".gz", ".bz2", ".xz", ".tar", ".tgz"]
                .iter()
                .any(|x| rel.ends_with(x))
            {
                out.push(rel);
            } else {
                let body = std::fs::read(&p).unwrap();
                out.push(format!("{rel} = {:?}", String::from_utf8_lossy(&body)));
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.join("\n    ")
}

struct Res {
    code: i32,
    out: Vec<u8>,
    files: String,
}

fn run_case(tool: &Path, case: &str) -> Res {
    let dir = fixture();
    let (mut code, mut out) = (0, Vec::new());
    let toks = words(case);
    for cmd in toks.split(|(w, q)| !q && w == ";") {
        let mut input = Vec::new();
        for stage in cmd.split(|(w, q)| !q && w == "|") {
            let (mut args, mut to) = (Vec::new(), None);
            for (w, q) in stage {
                match w.as_bytes() {
                    [b'<', ..] if !q && w.len() > 1 => {
                        input = std::fs::read(dir.path().join(&w[1..])).unwrap()
                    }
                    [b'>', ..] if !q && w.len() > 1 => to = Some(w[1..].to_string()),
                    _ => args.push(w.clone()),
                }
            }
            (code, out) = exec(tool, dir.path(), &args, std::mem::take(&mut input));
            if let Some(f) = to {
                std::fs::write(dir.path().join(f), std::mem::take(&mut out)).unwrap();
            }
            input = out.clone();
        }
    }
    Res {
        code,
        out,
        files: snapshot(dir.path()),
    }
}

fn show(b: &[u8]) -> String {
    let s = format!("{:?}", String::from_utf8_lossy(b));
    if s.len() > 400 {
        format!("{}...", &s[..s.floor_char_boundary(400)])
    } else {
        s
    }
}

/// Run each case with both tools; fail with a report of all differences
/// (and of known differences that are gone).
fn check(cases: &[&str]) {
    let Some([army, bb]) = tools() else {
        eprintln!("BUSYBOX is not set: skipped");
        return;
    };
    let (mut report, mut known_report) = (String::new(), String::new());
    let mut bad = 0;
    for case in cases {
        let (known, case) = match case.strip_prefix("? ") {
            Some(c) => (true, c),
            None => (false, *case),
        };
        let (a, b) = (run_case(&army, case), run_case(&bb, case));
        let mut diffs = Vec::new();
        if a.code != b.code {
            diffs.push(format!(
                "  exit code: armybox {}, busybox {}",
                a.code, b.code
            ));
        }
        if a.out != b.out {
            diffs.push(format!(
                "  stdout:\n    armybox: {}\n    busybox: {}",
                show(&a.out),
                show(&b.out)
            ));
        }
        if a.files != b.files {
            diffs.push(format!(
                "  files:\n    armybox: {}\n    busybox: {}",
                a.files, b.files
            ));
        }
        let text = format!("\n$ {case}\n{}\n", diffs.join("\n"));
        match (known, diffs.is_empty()) {
            (false, false) => {
                bad += 1;
                report += &text;
            }
            (true, true) => {
                bad += 1;
                report += &format!("\n$ {case}\n  now matches BusyBox: remove its '? ' mark\n");
            }
            (true, false) => known_report += &text,
            (false, true) => {}
        }
    }
    if !known_report.is_empty() {
        eprintln!("known differences:\n{known_report}");
    }
    assert!(bad == 0, "{bad} of {} cases fail:\n{report}", cases.len());
}

#[test]
fn text_basic() {
    check(&[
        "cat a.txt",
        "cat -n a.txt",
        "cat -b a.txt",
        // busybox-w32 has no -s; armybox squeezes like GNU.
        "? cat -s a.txt",
        "cat -A tabs.txt",
        "cat -e a.txt",
        "cat -vt tabs.txt",
        "cat -n a.txt nums.txt",
        "cat a.txt nums.txt",
        "cat <a.txt",
        "head -n 3 a.txt",
        "head -3 a.txt",
        "head -c 10 a.txt",
        "head -n -2 a.txt",
        "head a.txt nums.txt",
        "tail -n 3 a.txt",
        "tail -3 a.txt",
        "tail -n +3 a.txt",
        "tail -c 8 a.txt",
        "tail a.txt nums.txt",
        // armybox keeps the POSIX format "%d %d %d %s" (no 7-column fields).
        "? wc a.txt",
        "wc -l a.txt",
        "wc -w a.txt",
        "wc -c a.txt",
        "wc -m uni.txt",
        "wc -L a.txt",
        // POSIX format, as for "wc a.txt" above.
        "? wc a.txt nums.txt",
        "wc -l <a.txt",
        "rev a.txt",
        "tac a.txt",
        "tac nonl.txt a.txt",
        "nl a.txt",
        "nl -b a a.txt",
        "fold -w 5 a.txt",
        "fold -w 6 -s words.txt",
        "expand tabs.txt",
        "expand -t 4 tabs.txt",
        // Without -a, POSIX and GNU convert only leading blanks; BusyBox also
        // converts the first blanks after text ("a\tb       c").
        "? expand tabs.txt | unexpand",
        // BusyBox turns one blank before a tab stop into a tab; POSIX and GNU
        // convert only two or more ("no tabs here").
        "? expand tabs.txt | unexpand -a",
        "seq 5",
        "seq 2 5",
        "seq 1 3 10",
        "seq 5 -1 1",
        "seq -s , 5",
        "seq -w 8 10",
        "seq -w -s : -1 1",
        "cat a.txt | tee t.txt",
        "unix2dos <a.txt",
        "unix2dos <a.txt | dos2unix",
    ]);
}

#[test]
fn text_sort_uniq_cut_tr() {
    check(&[
        "sort a.txt",
        "sort -r a.txt",
        "sort -n nums.txt",
        "sort -rn nums.txt",
        "sort -g nums.txt",
        "sort -u a.txt",
        "sort -f a.txt",
        "sort -b a.txt",
        "sort -k2 a.txt",
        "sort -k2,2n a.txt",
        "sort -k2,2nr a.txt",
        "sort -k2,2n -k1,1r a.txt",
        "sort -t , -k2n csv.txt",
        "sort -t , -k2 -n csv.txt",
        "sort -s -k1,1 a.txt",
        "sort -c s1.txt",
        "sort -c a.txt",
        "sort -o out.txt a.txt",
        "sort a.txt nums.txt",
        "uniq a.txt",
        "sort a.txt | uniq -c",
        "sort a.txt | uniq -d",
        "sort a.txt | uniq -u",
        "uniq -i a.txt",
        "cut -d , -f2 csv.txt",
        "cut -d , -f1,3 csv.txt",
        "cut -d , -f2- csv.txt",
        "cut -c1-3 a.txt",
        "cut -b2-4 a.txt",
        "cut -f2 tabs.txt",
        "cut -s -f2 tabs.txt",
        "cut -d ' ' -f2 a.txt",
        "cut -c1-2 uni.txt",
        "tr a-z A-Z <a.txt",
        "tr -d aeiou <a.txt",
        "tr -s ' ' <words.txt",
        r"tr -c a-z '\n' <a.txt",
        "tr '[:lower:]' '[:upper:]' <a.txt",
        r"tr -cd '[:digit:]\n' <a.txt",
        r"tr -s '\n' <a.txt",
        "? paste s1.txt s2.txt",
        "? paste -d , s1.txt s2.txt",
        "paste -s s1.txt",
        "comm s1.txt s2.txt",
        "comm -12 s1.txt s2.txt",
        "comm -3 s1.txt s2.txt",
        "tsort pairs.txt",
    ]);
}

#[test]
fn grep() {
    check(&[
        "grep apple a.txt",
        "grep -i banana a.txt",
        "grep -v apple a.txt",
        "grep -c apple a.txt",
        "grep -n an a.txt",
        "grep -l apple a.txt nums.txt",
        "grep -L apple a.txt nums.txt",
        "grep -w fig a.txt",
        "grep -x 'fig 22' a.txt",
        "grep -E 'apple|fig' a.txt",
        "grep -F a.t a.txt",
        "grep -e apple -e fig a.txt",
        "grep -q apple a.txt",
        "grep -q nothing a.txt",
        "grep -o an a.txt",
        "grep -h apple a.txt a.txt",
        "grep -H apple a.txt",
        "grep '^[a-c]' a.txt",
        r"grep '[0-9]\{2\}' a.txt",
        "grep -E '[0-9]{2}' a.txt",
        "grep -E '^(apple|date) [0-9]$' a.txt",
        "grep -r x d",
        "? grep -i привіт uni.txt",
        "grep -c . uni.txt",
        "? grep '^.\\{5\\}$' uni.txt",
        "grep -s apple missing.txt",
        "grep apple missing.txt",
        "grep -A1 fig a.txt",
        "grep -B1 fig a.txt",
        "grep -C1 fig a.txt",
        "grep -m1 apple a.txt",
        "grep -on an a.txt",
        "grep -rn z d",
        "grep -nC1 apple a.txt",
        "grep -m1 -A1 fig a.txt",
        "grep -nv a a.txt",
        "grep '' nonl.txt",
        "cat a.txt | grep -c Banana",
    ]);
}

#[test]
fn sed() {
    check(&[
        "sed s/apple/APPLE/ a.txt",
        "sed s/a/A/g a.txt",
        "sed s/a/b/2 a.txt",
        "sed -n 2p a.txt",
        "sed -n 2,4p a.txt",
        "sed -n '$p' a.txt",
        "sed 3d a.txt",
        "sed '/^$/d' a.txt",
        "sed -n /fig/p a.txt",
        "sed -n s/apple/X/p a.txt",
        "sed '/apple/,/date/d' a.txt",
        r"sed -E 's/([a-z]+) ([0-9]+)/\2 \1/' a.txt",
        r"sed 's/\([a-z]*\) \([0-9]*\)/\2:\1/' a.txt",
        "sed -e s/a/1/ -e s/b/2/ a.txt",
        "sed '1i header' a.txt",
        "sed '$a footer' a.txt",
        "sed '2c changed' a.txt",
        "sed y/abc/xyz/ a.txt",
        "sed 's/[[:space:]]*$//' a.txt",
        "sed 's/^[[:space:]]*//' a.txt",
        "? sed s/./X/ uni.txt",
        "sed = s1.txt",
        "sed -n '$=' a.txt",
        "sed 1~2d a.txt",
        "sed G s1.txt",
        "sed 's/a/&&/g' s1.txt",
        "sed -i s/apple/pear/ a.txt",
        "sed 's/x/y/' nonl.txt",
        "sed p nonl.txt",
        "sed p nonl.txt s1.txt",
        "sed q a.txt",
        "sed 3q a.txt",
        "cat a.txt | sed -n '/Banana/='",
    ]);
}

#[test]
fn awk() {
    check(&[
        "awk '{print $1}' a.txt",
        "awk -F , '{print $2}' csv.txt",
        "awk 'NR>1' csv.txt",
        "awk '{s+=$2} END {print s}' a.txt",
        r#"awk '{print NR ": " $0}' a.txt"#,
        "awk 'length($0)>8' a.txt",
        r#"awk '{printf "%-10s|%5d\n", $1, $2}' a.txt"#,
        "awk -F , -v OFS=';' '{$1=$1; print}' csv.txt",
        "awk '/apple/ {c++} END {print c}' a.txt",
        "awk '{print toupper($1)}' a.txt",
        "awk 'BEGIN {print 2^10, 7/2, int(7/2), sqrt(16)}'",
        "awk '{a[$1]+=$2} END {for (k in a) print k, a[k]}' a.txt | sort",
        "awk '{print NF}' words.txt",
        r#"awk 'BEGIN {x="abc"; print substr(x,2,1), index(x,"c"), length(x)}'"#,
        r#"awk '{sub(/a/, "A"); print}' a.txt"#,
        r#"awk '{gsub(/[aeiou]/, ""); print}' a.txt"#,
        r#"awk 'BEGIN {n=split("a:b:c", p, ":"); print n, p[2]}'"#,
        "awk '{print $NF}' a.txt",
        "awk 'NR==2,NR==4' a.txt",
        "awk '$2 > 5 {print $1}' a.txt",
        "awk 'END {print NR}' a.txt",
        r#"awk '{print length($1)}' uni.txt"#,
        r#"? awk 'BEGIN {printf "%5.2f %x %o %e\n", 3.14159, 255, 8, 12345.678}'"#,
        "awk '!seen[$0]++' a.txt",
        r#"awk -F , 'NR>1 {sum+=$2} END {printf "%.1f\n", sum/(NR-1)}' csv.txt"#,
    ]);
}

#[test]
fn files() {
    check(&[
        "ls",
        "ls -a",
        "ls -A",
        "ls -1",
        "ls -C",
        "ls -x",
        "ls -r",
        "ls d",
        "ls -a d",
        "ls -R d",
        "ls -d d e",
        "ls -p",
        "ls -F",
        "ls -CF d e",
        "ls missing",
        "find d",
        "find d -type f",
        "find d -type d",
        "find d -name '*.txt'",
        "find . -maxdepth 1 -type f",
        "find d -mindepth 1",
        "find . -empty",
        "find d -name '*.log' -o -name x.txt",
        "find d -path '*sub*'",
        "find d -ipath '*SUB*'",
        "cp a.txt b.txt",
        "cp -r d d2",
        "cp a.txt nums.txt d",
        "cp d x",
        "mv a.txt m.txt",
        "mv d e",
        "mv a.txt nums.txt d",
        "rm a.txt",
        "rm -r d",
        "rm -f missing",
        "rm d",
        "rm missing",
        "mkdir n",
        "mkdir -p n/m/o",
        "mkdir d",
        "rmdir e",
        "rmdir d",
        "touch new.txt",
        "ln a.txt hard.txt",
        "basename /a/b/c.txt",
        "basename /a/b/c.txt .txt",
        "dirname /a/b/c.txt",
        "dirname c.txt",
        "cmp a.txt a.txt",
        "cmp a.txt nums.txt",
        // POSIX: the default is the normal format; busybox-w32 prints unified.
        "? diff s1.txt s2.txt",
        "diff -u s1.txt s2.txt",
        "diff -U0 s1.txt s2.txt",
        "diff s1.txt s1.txt",
        "split -l 3 a.txt part",
        "dd if=a.txt bs=5 count=2",
        "truncate -s 5 a.txt",
        "du -s d",
    ]);
}

#[test]
fn archives_and_sums() {
    check(&[
        "gzip -c a.txt | gunzip",
        "gzip a.txt",
        "gzip a.txt ; gunzip a.txt.gz",
        "gzip -c a.txt | gzip -t",
        "gzip a.txt ; gzip -t a.txt.gz",
        "gzip -k a.txt",
        "zcat <a.txt",
        "bzip2 -c a.txt | bunzip2",
        "bzip2 -c a.txt | bzcat",
        // busybox-w32 cannot compress xz: its pipe gives nothing
        "? xz -c a.txt | unxz",
        "? xz -c a.txt | xzcat",
        "tar cf t.tar d ; tar tf t.tar",
        "tar cf t.tar d ; mkdir x ; tar xf t.tar -C x",
        "tar czf t.tgz d ; tar tzf t.tgz",
        "tar czf t.tgz d ; mkdir x ; tar xzf t.tgz -C x",
        "tar -C d -cf t.tar x.txt ; tar tf t.tar",
        "tar cf - a.txt | tar tf -",
        "tar cf - a.txt | tar xOf -",
        "base64 a.txt",
        "base64 a.txt | base64 -d",
        "base32 a.txt",
        "md5sum a.txt",
        "md5sum a.txt nums.txt",
        "md5sum a.txt >s.md5 ; md5sum -c s.md5",
        "md5sum a.txt nums.txt >s.md5 ; cp nums.txt a.txt ; md5sum -c s.md5",
        "sha1sum a.txt",
        "sha256sum a.txt",
        "sha256sum a.txt nums.txt >s.sum ; sha256sum -c s.sum",
        "sha384sum a.txt",
        "sha512sum a.txt",
        "sha512sum <a.txt",
        "sha3sum a.txt",
        "sha3sum -a 256 a.txt",
        "sha3sum -a 512 a.txt",
        "cksum a.txt",
        "cksum a.txt nums.txt",
        "cksum <a.txt",
        "crc32 a.txt",
        "crc32 <a.txt",
        "od -c nonl.txt",
        "od -An -tx1 nonl.txt",
        "od -Ax -tx2 nonl.txt",
        "od -b a.txt",
        "od -tx1 -tc nonl.txt",
        "hexdump -C nonl.txt",
        "hexdump nonl.txt",
        "hd a.txt",
        "xxd nonl.txt",
        "xxd -p a.txt",
        "xxd -c 8 -g 1 nonl.txt",
        "strings a.txt",
    ]);
}

#[test]
fn misc() {
    check(&[
        "echo hello world",
        "echo -n hi",
        r"echo -e 'a\tb'",
        r"echo -ne 'a\x41\0101\c b'",
        r"echo -E 'a\tb'",
        r"printf '%s-%d\n' x 5",
        r"printf '%5.2f|%x|%o\n' 3.14159 255 8",
        r"printf '%-5s|\n' ab",
        r"printf '%c%c\n' A B",
        "expr 2 + 3",
        "expr 10 / 3",
        "expr 7 % 3",
        "expr length hello",
        "expr substr hello 2 3",
        r"expr abc : 'a\(.\)'",
        "expr 5 '>' 3",
        "test 1 -lt 2",
        "test -f a.txt",
        "test -d a.txt",
        "test abc = abc",
        "[ 2 -gt 1 ]",
        "true",
        "false",
        "factor 360",
        "cal 1 2024",
        "cal 9 1752",
        "cal 2024",
        "uname -s",
        "uname -sm",
    ]);
}

/// A file made by one tool must read back with the other.
#[test]
fn cross_formats() {
    let Some(t) = tools() else {
        eprintln!("BUSYBOX is not set: skipped");
        return;
    };
    // (make, read, known difference)
    let pairs = [
        ("gzip -c a.txt", "gunzip -c", false),
        ("bzip2 -c a.txt", "bunzip2 -c", false),
        ("xz -c a.txt", "unxz -c", false),
        ("base64 a.txt", "base64 -d", false),
        ("tar cf - a.txt", "tar xOf -", false),
    ];
    let mut report = String::new();
    for (make, read, known) in pairs {
        for (w, r) in [(0, 1), (1, 0)] {
            if w == 1 && make.starts_with("xz") {
                continue; // busybox-w32 cannot compress xz
            }
            let dir = fixture();
            let args = |s: &str| words(s).into_iter().map(|w| w.0).collect::<Vec<_>>();
            let (c1, made) = exec(&t[w], dir.path(), &args(make), Vec::new());
            let (c2, back) = exec(&t[r], dir.path(), &args(read), made);
            if (c1 != 0 || c2 != 0 || back != A_TXT.as_bytes()) != known {
                let who = ["armybox", "busybox"];
                report += &format!(
                    "\n{} {make} | {} {read}: exit {c1}/{c2}, got {} (known: {known})\n",
                    who[w],
                    who[r],
                    show(&back)
                );
            }
        }
    }
    assert!(report.is_empty(), "cross-format failures:{report}");
}
