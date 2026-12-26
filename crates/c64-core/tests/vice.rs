//! The VICE project's test programs. They report through $D7FF, and many are judged by comparing
//! the picture with a reference. The `-failing.txt` lists name those we don't pass yet: the test
//! fails if one of the others breaks, or if a listed one starts to pass.

use c64_core::cartridge::Cartridge;
use c64_core::cia::CiaModel;
use c64_core::drive::{Disk, ROM_SIZE};
use c64_core::machine::{C64, Chips};
use c64_core::memory::Roms;
use c64_core::sid::SidModel;
use c64_core::vic::VicModel;
use c64_core::video::{FRAME_WIDTH, PALETTE};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

struct Test {
    name: String,
    /// Cartridges can also run on their own.
    program: Option<PathBuf>,
    cartridge: Option<PathBuf>,
    reference: Option<PathBuf>,
    disk: Option<PathBuf>,
    chips: Chips,
    expected: Expected,
    limit: u64,
}

#[derive(Clone, Copy)]
enum Expected {
    Success,
    /// Programs that report an error when all is well.
    Error,
    /// Programs that should stop the CPU or never finish.
    Timeout,
}

fn read_tests(list: &str, folder: &Path) -> Vec<Test> {
    list.lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| {
            let fields: Vec<&str> = line.split(',').collect();
            let folder = folder.join(fields[0]);
            // The last field is a disk image, a cartridge or the versions of the chips.
            let option = fields.get(4).copied();
            let is_cartridge = |file: &&str| file.ends_with(".crt");
            let cartridge = [fields[1]].into_iter().chain(option).find(is_cartridge);
            let disk = option.filter(|option| option.contains('.') && !is_cartridge(option));
            let mut chips = Chips::C64;
            for option in option.unwrap_or_default().split('+') {
                match option {
                    "cia-new" => chips.cia = CiaModel::Mos6526A,
                    "vicii-new" => chips.vic = VicModel::Mos8565,
                    "sid-new" => chips.sid = SidModel::Mos8580,
                    "ntsc" => chips = chips.ntsc(),
                    "ntsc-old" => chips.vic = VicModel::Mos6567R56A,
                    _ => {}
                }
            }
            // Many pictures were made with an old and a new chip.
            let picture = fields[2]
                .strip_prefix("screenshot")
                .map(|chip| format!("{}{chip}.png", fields[1]));
            Test {
                name: match option {
                    Some(option) => format!("{}/{} with {option}", fields[0], fields[1]),
                    None => format!("{}/{}", fields[0], fields[1]),
                },
                disk: disk.map(|disk| folder.join(disk)),
                chips,
                expected: match fields[2] {
                    "error" => Expected::Error,
                    "timeout" => Expected::Timeout,
                    _ => Expected::Success,
                },
                program: (!is_cartridge(&fields[1])).then(|| folder.join(fields[1])),
                cartridge: cartridge.map(|file| folder.join(file)),
                reference: picture.map(|name| folder.join("references").join(name)),
                limit: fields[3].parse().unwrap(),
            }
        })
        .collect()
}

/// Reads a picture and matches every pixel to the nearest colour of the C64.
fn read_reference(path: &Path) -> Vec<u8> {
    let file = std::io::BufReader::new(std::fs::File::open(path).unwrap());
    let mut decoder = png::Decoder::new(file);
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder.read_info().unwrap();
    let mut data = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut data).unwrap();
    assert_eq!(info.width as usize, FRAME_WIDTH);
    data.chunks(info.color_type.samples())
        .map(|pixel| {
            let distance = |color: &u32| -> i32 {
                let [_, rgb @ ..] = color.to_be_bytes();
                rgb.iter()
                    .zip(pixel)
                    .map(|(&a, &b)| (a as i32 - b as i32).pow(2))
                    .sum()
            };
            (0..16)
                .min_by_key(|&n| distance(&PALETTE[n as usize]))
                .unwrap()
        })
        .collect()
}

fn run(
    test: &Test,
    roms: Roms,
    drive_rom: Option<Box<[u8; ROM_SIZE]>>,
    output: Option<&Path>,
) -> Result<(), String> {
    let read = |path: &PathBuf| {
        std::fs::read(path).map_err(|e| {
            format!(
                "{}: {e}\nRun scripts/fetch-test-data.ps1 first.",
                path.display()
            )
        })
    };
    let cartridge = match &test.cartridge {
        Some(path) => Some(Cartridge::from_crt(&read(path)?)?),
        None => None,
    };
    let mut c64 = C64::new(roms, cartridge, test.chips);
    if let Some(rom) = drive_rom {
        c64.connect_drive(rom);
        let disk = test.disk.as_ref().map(|path| {
            let image = std::fs::read(path).unwrap();
            Disk::from_image(&image).unwrap()
        });
        c64.memory.drive.as_mut().unwrap().insert(disk);
    }
    if let Some(program) = &test.program {
        let program = read(program)?;
        while !c64.screen_text().contains("READY.") {
            if c64.cycle() > test.limit {
                return Err("BASIC didn't start".into());
            }
            c64.run_frame();
        }
        (0..5).for_each(|_| c64.run_frame());
        let start = c64.load_prg(&program)?;
        c64.type_text(&start);
    }

    // The limits allow for VICE's own slower start.
    while c64.memory.debug_register.is_none() && c64.cycle() < test.limit {
        c64.tick();
    }
    let result = c64.memory.debug_register;
    let Some(reference) = &test.reference else {
        return match (test.expected, result) {
            (Expected::Success, Some(0)) | (Expected::Timeout, None) => Ok(()),
            (Expected::Error, Some(code)) if code != 0 => Ok(()),
            (_, Some(code)) => Err(format!("exit code {code:02X}")),
            (_, None) => Err("timed out".into()),
        };
    };
    // VICE takes its picture at once, which includes the frame in progress.
    c64.run_frame();
    if let Some(folder) = output {
        let name = test.name.replace('/', "_");
        c64_files::save_png(&folder.join(format!("{name}.png")), c64.frame()).unwrap();
    }
    let expected = read_reference(reference);
    if expected.len() != c64.frame().len() {
        return Err("the picture has another size".into());
    }
    let different: Vec<usize> = (0..expected.len())
        .filter(|&i| expected[i] != c64.frame()[i])
        .collect();
    match different.first() {
        None => Ok(()),
        Some(i) => Err(format!(
            "{} pixels differ, the first at {},{}: got {}, expected {}",
            different.len(),
            i % FRAME_WIDTH,
            i / FRAME_WIDTH,
            c64.frame()[*i],
            expected[*i]
        )),
    }
}

/// Set VICE_TEST to run only tests whose name contains it, and VICE_OUTPUT to a folder to
/// save our pictures there.
fn run_all(chip: &str, list: &str, known: &str) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    if !root.join("roms/kernal.bin").exists() {
        println!("skipped: no original ROMs");
        return;
    }
    let roms = c64_files::load_roms(&root.join("roms")).unwrap();
    // The other tests run without the drive, which saves time.
    let mut drive_rom = None;
    if chip == "drive" {
        drive_rom = c64_files::load_drive_rom(&root.join("roms")).unwrap();
        if drive_rom.is_none() {
            println!("skipped: no drive ROM");
            return;
        }
    }
    let filter = std::env::var("VICE_TEST").unwrap_or_default();
    let output = std::env::var_os("VICE_OUTPUT").map(PathBuf::from);
    let mut tests = read_tests(list, &root.join("test-data").join(chip));
    tests.retain(|test| test.name.contains(&filter));

    let next = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let mut results: Vec<(&str, Result<(), String>)> = std::thread::scope(|scope| {
        let work = || {
            let mut results = Vec::new();
            while let Some(test) = tests.get(next.fetch_add(1, Ordering::Relaxed)) {
                results.push((
                    test.name.as_str(),
                    run(test, roms.clone(), drive_rom.clone(), output.as_deref()),
                ));
            }
            results
        };
        let workers: Vec<_> = (0..threads).map(|_| scope.spawn(work)).collect();
        workers
            .into_iter()
            .flat_map(|worker| worker.join().unwrap())
            .collect()
    });
    results.sort_by_key(|(name, _)| *name);

    let known: Vec<&str> = known
        .lines()
        .filter(|line| !line.starts_with('#'))
        .collect();
    let mut surprises = Vec::new();
    for (name, result) in &results {
        match result {
            Ok(()) if known.contains(name) => surprises.push(format!("{name}: passes now")),
            Err(e) if !known.contains(name) => surprises.push(format!("{name}: {e}")),
            Err(e) => println!("known failure: {name}: {e}"),
            Ok(()) => {}
        }
    }
    let passed = results.iter().filter(|(_, result)| result.is_ok()).count();
    println!("{passed} of {} programs pass", results.len());
    assert!(
        surprises.is_empty(),
        "{passed} pass; unexpected:\n{}",
        surprises.join("\n")
    );
}

#[test]
fn vicii_programs() {
    run_all(
        "vicii",
        include_str!("vice-vicii.txt"),
        include_str!("vice-vicii-failing.txt"),
    );
}

#[test]
fn sid_programs() {
    run_all(
        "sid",
        include_str!("vice-sid.txt"),
        include_str!("vice-sid-failing.txt"),
    );
}

#[test]
fn drive_programs() {
    run_all(
        "drive",
        include_str!("vice-drive.txt"),
        include_str!("vice-drive-failing.txt"),
    );
}

#[test]
fn cia_programs() {
    run_all(
        "cia",
        include_str!("vice-cia.txt"),
        include_str!("vice-cia-failing.txt"),
    );
}

#[test]
fn cpu_programs() {
    run_all(
        "cpu",
        include_str!("vice-cpu.txt"),
        include_str!("vice-cpu-failing.txt"),
    );
}

#[test]
fn carts_programs() {
    run_all(
        "carts",
        include_str!("vice-carts.txt"),
        include_str!("vice-carts-failing.txt"),
    );
}

#[test]
fn interrupts_programs() {
    run_all(
        "interrupts",
        include_str!("vice-interrupts.txt"),
        include_str!("vice-interrupts-failing.txt"),
    );
}
