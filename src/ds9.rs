//! Pick a pixel by clicking on it in a running SAOImage DS9, through XPA (https://ds9.si.edu/doc/ref/xpa.html).
//! The `xpaget` program of the XPA tools is run directly, with its arguments as a list: no shell is ever involved, and
//! nothing of what DS9 says is used as a command. Before the click it is checked that DS9 shows this file, this part
//! of it (by the size and the keywords of the place in the sky) and no block factor; after the click, that DS9 still
//! shows the same frame and file. The wait is `iexam any`: a click picks, `Escape` in DS9 cancels.
use crate::fits;
use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const QUICK: Duration = Duration::from_secs(10);

/// What the click gave, and what was checked around it.
#[derive(Debug, Clone, PartialEq)]
pub struct Pick {
    pub viewer: String,
    pub x: f64,
    pub y: f64,
    pub frame: String,
    pub file: String,
    pub event: String,
    pub checks: Vec<String>,
}

#[derive(Debug, PartialEq)]
pub enum Error {
    /// The user cancelled (Escape in DS9), or the wait ran out
    Cancelled(String),
    Failed(String),
}

impl From<String> for Error {
    fn from(s: String) -> Self {
        Error::Failed(s)
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Cancelled(s) | Error::Failed(s) => f.write_str(s),
        }
    }
}

/// Runs `xpaget` with these arguments and returns what it prints. A program that does not answer in `wait` is stopped.
fn xpaget(args: &[&str], wait: Option<Duration>) -> Result<String, String> {
    let tool = std::env::var_os("ASTROCRAB_XPAGET").unwrap_or_else(|| "xpaget".into());
    let mut child = Command::new(&tool)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                "xpaget was not found: install the XPA tools (Debian and Ubuntu: `xpa-tools`; macOS: `brew install xpa`) \
                 or put the folder of xpaget in PATH. DS9 itself carries them in its own folder"
                    .to_string()
            } else {
                format!("xpaget could not be run: {e}")
            }
        })?;
    let read = |mut s: Box<dyn Read + Send>| {
        std::thread::spawn(move || {
            let mut buf = vec![];
            let _ = s.by_ref().take(16 << 20).read_to_end(&mut buf);
            buf
        })
    };
    let out = read(Box::new(child.stdout.take().ok_or("no output pipe")?));
    let err = read(Box::new(child.stderr.take().ok_or("no error pipe")?));
    let start = Instant::now();
    let status = loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(s) => break s,
            None if wait.is_some_and(|w| start.elapsed() > w) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "DS9 did not answer `{}` in {} s: it may be busy, waiting for a click or a key from an earlier request. \
                     Click once on its image, or press a key over it, and try again",
                    args.iter().skip(1).copied().collect::<Vec<_>>().join(" "),
                    wait.map_or(0, |w| w.as_secs())
                ));
            }
            None => std::thread::sleep(Duration::from_millis(40)),
        }
    };
    let out = String::from_utf8_lossy(&out.join().unwrap_or_default()).into_owned();
    let err = String::from_utf8_lossy(&err.join().unwrap_or_default()).into_owned();
    if !status.success() || err.contains("XPA$ERROR") || out.starts_with("XPA$ERROR") {
        return Err(explain(args.first().copied().unwrap_or(""), &format!("{err}{out}")));
    }
    Ok(out)
}

/// What XPA says, in words that say what to do. The text of XPA is kept at the end, cleaned of control characters.
fn explain(target: &str, said: &str) -> String {
    let said: String = said.chars().filter(|c| !c.is_control() || *c == '\n').collect::<String>().trim().to_string();
    let hint = if said.contains("handshake") {
        "DS9 is busy: it is probably still waiting for a click or a key from an earlier request. Click once on the image, \
         or press a key over it, and try again"
    } else if said.contains("no 'xpaget' access points match") {
        "no such DS9 is running (it may have been closed)"
    } else {
        "XPA could not do it"
    };
    format!("{hint} [{target}: {}]", said.lines().next().unwrap_or(""))
}

/// The DS9 programs that are running: `(name, access point)` for each line `DS9 NAME gs ACCESS USER` of the XPA name server.
pub fn viewers() -> Result<Vec<(String, String)>, String> {
    // Without any XPA program running there is no name server to ask, and that is the same as no viewer.
    match xpaget(&["xpans"], Some(QUICK)) {
        Ok(list) => Ok(parse_viewers(&list)),
        Err(e) if e.contains("no such DS9") => Ok(vec![]),
        Err(e) => Err(e),
    }
}

pub fn parse_viewers(list: &str) -> Vec<(String, String)> {
    list.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            (f.len() >= 4 && f[0] == "DS9").then(|| (f[1].to_string(), f[3].to_string()))
        })
        .collect()
}

/// A viewer by its name (as `-title` gave it) or by its access point; with no name, the only one there is.
pub fn choose(name: Option<&str>, all: &[(String, String)]) -> Result<(String, String), String> {
    let list = || all.iter().map(|(n, a)| format!("{n} ({a})")).collect::<Vec<_>>().join(", ");
    match (name, all) {
        (_, []) => {
            Err("no DS9 is running that XPA can see: start DS9 on the image first (`ds9 image.fits &`), on this \
                        computer and with the same XPA settings as this shell"
                .into())
        }
        (None, [one]) => Ok(one.clone()),
        (None, _) => Err(format!(
            "{} DS9 viewers are running ({}): say which one with `--ds9 NAME`, the name that `ds9 -title NAME` gave it",
            all.len(),
            list()
        )),
        (Some(n), _) => {
            let found: Vec<_> = all.iter().filter(|(vn, va)| vn == n || va == n).collect();
            match found.as_slice() {
                [one] => Ok((*one).clone()),
                [] => Err(format!("no DS9 is called {n:?}; running: {}", list())),
                _ => Err(format!(
                    "{} DS9 viewers are called {n:?}: use the access point instead of the name (one of: {})",
                    found.len(),
                    found.iter().map(|(_, a)| a.as_str()).collect::<Vec<_>>().join(", ")
                )),
            }
        }
    }
}

/// The text of a header from DS9, which is the cards one after another, with or without line ends.
fn cards(header: &str) -> Vec<String> {
    let flat: String = header.chars().filter(|c| *c != '\n' && *c != '\r').collect();
    if header.lines().count() > 3 {
        return header.lines().map(str::to_string).collect();
    }
    flat.as_bytes().chunks(80).map(|c| String::from_utf8_lossy(c).into_owned()).collect()
}

fn card_value(cards: &[String], key: &str) -> Option<String> {
    cards.iter().find_map(|c| {
        let (k, v) = c.split_once('=')?;
        (k.trim() == key).then(|| {
            let v = v.split('/').next().unwrap_or("").trim();
            v.trim_matches('\'').trim().to_string()
        })
    })
}

/// Keywords that say where a pixel is in the sky: the same part of the same file has the same ones.
const PLACE: &[&str] = &[
    "CTYPE1", "CTYPE2", "CRVAL1", "CRVAL2", "CRPIX1", "CRPIX2", "CD1_1", "CD1_2", "CD2_1", "CD2_2", "CDELT1", "CDELT2",
    "PC1_1", "PC1_2", "PC2_1", "PC2_2", "CROTA2", "LONPOLE", "LATPOLE", "EQUINOX", "RADESYS",
];

/// Does the header that DS9 shows belong to the part that was read? The size and every place keyword that DS9 gives must
/// agree, and DS9 must give the ones that the file has.
pub fn same_part(ds9_header: &str, image: &fits::Image) -> Result<(), String> {
    let c = cards(ds9_header);
    let (w, h) = (card_value(&c, "NAXIS1"), card_value(&c, "NAXIS2"));
    let size = |v: &Option<String>| v.as_ref().and_then(|v| v.parse::<f64>().ok());
    if size(&w) != Some(image.width) || size(&h) != Some(image.height) {
        return Err(format!(
            "DS9 shows an image of {} x {} pixels and the file's is {} x {}: it is another file, or another part of it (HDU)",
            w.unwrap_or("?".into()),
            h.unwrap_or("?".into()),
            image.width,
            image.height
        ));
    }
    let mut wrong = vec![];
    for key in PLACE {
        let (theirs, ours) =
            (card_value(&c, key), image.header.text(key).map(|t| t.trim().trim_matches('\'').trim().to_string()));
        match (theirs, ours) {
            (Some(a), Some(b)) => {
                let num = |t: &str| t.replace(['D', 'd'], "E").parse::<f64>();
                let same = match (num(&a), num(&b)) {
                    (Ok(a), Ok(b)) => (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1e-30),
                    _ => a == b,
                };
                if !same {
                    wrong.push(format!("{key}: DS9 {a}, file {b}"));
                }
            }
            (None, Some(b)) if key.starts_with("CRVAL") || key.starts_with("CRPIX") || key.starts_with("CTYPE") => {
                wrong.push(format!("{key}: DS9 has none, file {b}"))
            }
            _ => {}
        }
    }
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "DS9 shows a part whose place in the sky differs from the one read ({}): the click would be converted with the wrong WCS",
            wrong.join("; ")
        ))
    }
}

/// `file.fits[SCI2][*,2]`, `file.fits[2]` or `file.fits` to the file: DS9 writes the part and the section after the name.
fn strip_part(file: &str) -> &str {
    let mut file = file;
    while file.ends_with(']') {
        match file.rfind('[') {
            Some(i) if i > 0 => file = &file[..i],
            _ => break,
        }
    }
    file
}

fn same_file(a: &str, b: &str) -> bool {
    let (a, b) = (strip_part(a.trim()), strip_part(b.trim()));
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

/// The macro string asked of `iexam`: the file goes last, so it may have any character.
const MACRO: &str = "{'$x|$y|$width|$height|$filename'}";

/// What `iexam any` printed for the macro: `EVENT 'x|y|w|h|file'`, where the event is `<1>` for a click with the first button
/// or the name of a key.
pub fn parse_iexam(out: &str) -> Result<(String, f64, f64, f64, f64, String), String> {
    let out = out.trim();
    let (event, rest) = out.split_once(char::is_whitespace).ok_or_else(|| format!("DS9 answered `{out}`"))?;
    let rest = rest.trim().trim_matches('\'');
    let mut f = rest.splitn(5, '|');
    let mut num = |what: &str| -> Result<f64, String> {
        f.next()
            .and_then(|t| t.trim().parse::<f64>().ok())
            .filter(|v| v.is_finite())
            .ok_or_else(|| format!("DS9 gave no number for {what}: `{out}`"))
    };
    let (x, y, w, h) = (num("x")?, num("y")?, num("the width")?, num("the height")?);
    Ok((event.to_string(), x, y, w, h, f.next().unwrap_or("").trim().to_string()))
}

/// Wait for a click on the image shown by the viewer and return where it was, in image pixels (the centre of the first
/// pixel is 1,1). `image` is the file that was read and `path` its name.
pub fn pick(
    name: Option<&str>,
    path: &str,
    image: &fits::Image,
    wait: Duration,
    say: &dyn Fn(&str),
) -> Result<Pick, Error> {
    let (viewer, access) = choose(name, &viewers()?)?;
    let target = access.as_str();
    let version = xpaget(&[target, "version"], Some(QUICK))?;
    let mut checks = vec![format!("viewer {viewer}: {}", version.trim())];
    let file = xpaget(&[target, "file"], Some(QUICK))?.trim().to_string();
    if file.is_empty() {
        return Err(Error::Failed(format!("DS9 {viewer} has no image loaded in the current frame: load {path} in it")));
    }
    if !same_file(&file, path) {
        return Err(Error::Failed(format!(
            "DS9 {viewer} shows {file:?}, and the image given is {path:?}: they are not the same file. Load the image in DS9, \
             or give the file that DS9 shows. Nothing was picked"
        )));
    }
    checks.push(format!("the file DS9 shows is the one given ({file})"));
    let block = xpaget(&[target, "block"], Some(QUICK))?;
    let block = block.split_whitespace().next().unwrap_or("");
    if block != "1" {
        return Err(Error::Failed(format!(
            "DS9 {viewer} has block {block}: its image coordinates are those of the blocked image. Set `Analysis > Block Parameters` to 1 \
             (`xpaset -p {viewer} block to 1`) and click again"
        )));
    }
    let header = xpaget(&[target, "fits", "header"], Some(QUICK))?;
    same_part(&header, image)?;
    checks.push("the part (HDU) that DS9 shows has the size and the place in the sky of the one read".into());
    let frame = xpaget(&[target, "frame"], Some(QUICK))?.trim().to_string();
    say(&format!(
        "Click on the source in DS9 ({viewer}, frame {frame}). Left button picks; Escape in DS9 cancels; Ctrl-C here also cancels \
         (DS9 then waits until you click or press a key once)."
    ));
    let start = Instant::now();
    loop {
        let left = wait.saturating_sub(start.elapsed());
        if left.is_zero() {
            return Err(Error::Cancelled(format!(
                "no click in {} s. DS9 {viewer} is still waiting for one: click once or press a key in it to free it",
                wait.as_secs()
            )));
        }
        let out = xpaget(&[target, "iexam", "any", MACRO], Some(left)).map_err(|e| {
            if e.starts_with("DS9 did not answer") && start.elapsed() >= wait {
                Error::Cancelled(format!(
                    "no click in {} s. DS9 {viewer} is still waiting for one: click once or press a key in it to free it",
                    wait.as_secs()
                ))
            } else {
                // DS9 answers with an error when the frame is changed under the wait: say that, if it is what happened.
                match xpaget(&[target, "frame"], Some(QUICK)) {
                    Ok(now) if now.trim() != frame => Error::Failed(format!(
                        "the current frame of DS9 changed from {frame} to {} while waiting, and DS9 stopped the request ({e}). \
                         Nothing was picked; click again without changing frame",
                        now.trim()
                    )),
                    _ => Error::Failed(e),
                }
            }
        })?;
        let (event, x, y, w, h, clicked_file) = parse_iexam(&out)?;
        match event.as_str() {
            "<1>" => {
                if (w, h) != (image.width, image.height) {
                    return Err(Error::Failed(format!(
                        "the click was on an image of {w} x {h} pixels and the file's is {} x {}: the frame shows something else now",
                        image.width, image.height
                    )));
                }
                if !same_file(&clicked_file, path) {
                    return Err(Error::Failed(format!(
                        "the click was on {clicked_file:?}, not on {path:?}: the frame or the image changed while waiting"
                    )));
                }
                let after = xpaget(&[target, "frame"], Some(QUICK))?.trim().to_string();
                if after != frame {
                    return Err(Error::Failed(format!(
                        "the current frame of DS9 changed from {frame} to {after} while waiting: the click may belong to either. \
                         Nothing was picked; click again without changing frame"
                    )));
                }
                if !(0.5..image.width + 0.5).contains(&x) || !(0.5..image.height + 0.5).contains(&y) {
                    return Err(Error::Failed(format!(
                        "the click is outside the image ({x}, {y}); the image is {} x {}",
                        image.width, image.height
                    )));
                }
                checks.push(format!("the click was on the same file and frame ({frame}), image {w} x {h}"));
                return Ok(Pick { viewer, x, y, frame, file: clicked_file, event, checks });
            }
            "Escape" => return Err(Error::Cancelled("cancelled with Escape in DS9: nothing was picked".into())),
            other => say(&format!("ignored {other}: click with the left button, or Escape to cancel")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn viewers_are_read_from_the_name_server() {
        let l = "DS9 ds9 gs /tmp/xpa/DS9_ds9.1 me\nDS9 other gs 127.0.0.1:4242 me\nXPA x gs y me\n\n";
        let v = parse_viewers(l);
        assert_eq!(v.len(), 2);
        assert_eq!(choose(Some("other"), &v).unwrap().1, "127.0.0.1:4242");
        assert_eq!(choose(Some("/tmp/xpa/DS9_ds9.1"), &v).unwrap().0, "ds9");
        assert!(choose(None, &v).unwrap_err().contains("2 DS9 viewers"));
        assert!(choose(Some("nobody"), &v).unwrap_err().contains("no DS9 is called"));
        assert_eq!(choose(None, &v[..1]).unwrap().0, "ds9");
        assert!(choose(None, &[]).unwrap_err().contains("no DS9 is running"));
        let two = vec![("a".to_string(), "x".to_string()), ("a".to_string(), "y".to_string())];
        assert!(choose(Some("a"), &two).unwrap_err().contains("access point"));
    }

    #[test]
    fn a_click_is_read_with_any_file_name() {
        let (e, x, y, w, h, f) = parse_iexam("<1> '103.5|212|256|256|/data/my|odd file [1].fits'\n").unwrap();
        assert_eq!(
            (e.as_str(), x, y, w, h, f.as_str()),
            ("<1>", 103.5, 212.0, 256.0, 256.0, "/data/my|odd file [1].fits")
        );
        assert_eq!(parse_iexam("Escape '1|1|2|2|f'").unwrap().0, "Escape");
        assert!(parse_iexam("<1> 'a|b|c|d|f'").is_err());
        assert!(parse_iexam("<1> 'nan|1|2|2|f'").is_err());
        assert!(parse_iexam("").is_err());
    }

    #[test]
    fn part_names_are_stripped_and_cards_are_split() {
        assert_eq!(strip_part("/a/b.fits[2]"), "/a/b.fits");
        assert_eq!(strip_part("/a/b.fits[SCI2][*,2]"), "/a/b.fits");
        assert_eq!(strip_part("/a/[b].fits"), "/a/[b].fits");
        let one_line = format!("{:<80}{:<80}", "NAXIS1  =                  256", "CRVAL1  =                150.1 / ra");
        let c = cards(&one_line);
        assert_eq!(card_value(&c, "NAXIS1").as_deref(), Some("256"));
        assert_eq!(card_value(&c, "CRVAL1").as_deref(), Some("150.1"));
        assert_eq!(card_value(&c, "CTYPE1"), None);
    }
}
