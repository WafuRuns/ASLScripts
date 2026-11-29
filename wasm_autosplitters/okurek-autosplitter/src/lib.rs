use asr::{
    future::next_tick,
    settings::Gui,
    signature::Signature,
    timer::{self, TimerState},
    watcher::Watcher,
    Address, Process,
};

asr::async_main!(stable);

#[derive(Gui)]
struct Settings {
    /// Remove loads (don't move in loading screens!)
    #[default = true]
    remove_loads: bool,
}

fn get_scene_tree(process: &Process, module_address: Address) -> Option<Address> {
    const SIGNATURE: Signature<18> =
        Signature::new("48 C7 05 ?? ?? ?? ?? 00 00 00 00 E9 ?? ?? ?? ?? 85 C0");

    // TODO: Experimental, for some reason, get_module_range returns a different size than expected
    let correct_module_size: u64 = 0x515E000;

    let signature_address =
        SIGNATURE.scan_process_range(process, (module_address.value(), correct_module_size))?;

    let rip_offset: i32 = process.read(signature_address + 3).ok()?;
    let instruction_end = signature_address.value().wrapping_add(11);
    let scene_tree_ptr_address = instruction_end.wrapping_add(rip_offset as i64 as u64);

    let scene_tree_val: u64 = process.read(scene_tree_ptr_address).ok()?;

    if scene_tree_val == 0 {
        return None;
    }

    Some(Address::from(scene_tree_val))
}

fn get_root(process: &Process, scene_tree: Address) -> Option<Address> {
    let root_val: u64 = process.read(scene_tree + 0x2C0).ok()?;

    if root_val == 0 {
        return None;
    }

    Some(Address::from(root_val))
}

fn get_base(process: &Process, root: Address) -> Option<Address> {
    let base: u64 = process.read(root + 0x170).ok()?;

    if base == 0 {
        return None;
    }

    Some(Address::from(base))
}

struct PointerPath {
    shift: u64,
    offsets: &'static [u64],
}

impl PointerPath {
    fn read<T: bytemuck::Pod>(&self, process: &Process, base: Address) -> Option<T> {
        let mut current_address: u64 = process.read(base + self.shift).ok()?;

        if current_address == 0 {
            return None;
        }

        let (last_offset, path) = self.offsets.split_last()?;

        for &offset in path {
            current_address = process.read(Address::from(current_address + offset)).ok()?;
            if current_address == 0 {
                return None;
            }
        }

        process
            .read(Address::from(current_address + last_offset))
            .ok()
    }
}

struct GameState {
    loading_state: PointerPath,
    current_day: PointerPath,
}

const GAME_STATE: GameState = GameState {
    loading_state: PointerPath {
        shift: 0x28,
        offsets: &[0x68, 0x28, 0x68],
    },
    current_day: PointerPath {
        shift: 0x10,
        offsets: &[0x68, 0x28, 0x8],
    },
};

async fn main() {
    let mut settings = Settings::register();
    settings.update();

    loop {
        let process = Process::wait_attach("OKUREK.exe").await;
        process
            .until_closes(async {
                // TODO: Load some initial information from the process.
                loop {
                    settings.update();

                    let module_address = match process.get_module_range("OKUREK.exe") {
                        Ok(range) => range.0,
                        Err(_) => {
                            next_tick().await;
                            return;
                        }
                    };

                    let mut loading_state_watcher: Watcher<u32> = Watcher::new();
                    let mut current_day_watcher: Watcher<u32> = Watcher::new();

                    let base = match get_scene_tree(&process, module_address)
                        .and_then(|scene_tree| get_root(&process, scene_tree))
                        .and_then(|root| get_base(&process, root))
                    {
                        Some(b) => b,
                        None => {
                            next_tick().await;
                            continue;
                        }
                    };

                    loop {
                        let loading_state_state = loading_state_watcher
                            .update(GAME_STATE.loading_state.read::<u32>(&process, base));
                        let current_day_state = current_day_watcher
                            .update(GAME_STATE.current_day.read::<u32>(&process, base));

                        if timer::state() == TimerState::Running {
                            if let Some(current_day) = current_day_state {
                                if current_day.current != current_day.old {
                                    timer::split();
                                }
                            }

                            if settings.remove_loads {
                                if let Some(loading_state) = loading_state_state {
                                    if loading_state.current == 1 || loading_state.current == 2 {
                                        timer::pause_game_time();
                                    } else {
                                        timer::resume_game_time();
                                    }
                                }
                            }
                        }

                        next_tick().await;
                    }
                }
            })
            .await;
    }
}
