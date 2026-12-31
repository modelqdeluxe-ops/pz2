//! The turns of a world that nobody plays here ([`crate::served`]).

use super::*;
use crate::net;
use crate::served::plan::{self, Plan};
use crate::served::{self, Order};
use pz_lua_api::shared_world;

/// Turns of the world in a second: twice those of the original's server.
const TURNS: u32 = 20;
/// The same while there is nobody: only to hear who comes.
const EMPTY_TURNS: u32 = 5;
/// How many of the turns that take too long are told: the first ones say it
/// all.
const SLOW_ONES: u32 = 100;
/// How often it says how it goes.
const TELL: Duration = Duration::from_secs(2);

/// How the turns go since it was last told.
#[derive(Default)]
struct Pulse {
    turns: u32,
    time: Duration,
    worst: Duration,
    /// Those that took longer than a turn has.
    late: u32,
}

impl Pulse {
    fn count(&mut self, took: Duration, room: Duration) {
        self.turns += 1;
        self.time += took;
        self.worst = self.worst.max(took);
        self.late += u32::from(took > room);
    }
}

/// Opens the world of the server in `folder` and keeps it until it is told
/// to stop.
pub fn serve(folder: &std::path::Path, launch: Launch, plan: Plan) -> crate::failure::EngineResult<()> {
    let _retirement_boundary = HostRetirementBoundary;
    shared_world::set_dedicated();
    pz_anim::library::nobody_looks();
    pz_render::nobody_looks();
    crate::guard::contain_faults();
    net::set_goes_on_empty(plan.goes_on_empty);
    net::set_plan(Some(net::Plan::Host { port: plan.port, password: plan.password.clone(), name: String::new() }));
    let rules = std::fs::read_to_string(folder.join(plan::RULES)).unwrap_or_default();
    served::set_rules(plan::pairs(&rules).map(|(k, v)| (k.to_string(), v)).collect());
    served::set_house(net::house::House::new(folder, &plan));
    let orders = served::orders();
    crate::guard::mods::tell(true);
    served::say("fase", &["abriendo"]);
    let mut app = headless_app(launch)?;
    app.boot_server()?;
    let mut keeper = Turns { folder: folder.to_path_buf(), plan, orders, stops: false, saved: Instant::now(), told: Instant::now(), pulse: Pulse::default(), open: false, company: false, untidy: false, tables: 0, slow_ones: 0, saving: None };
    let done = keeper.run(&mut app);
    if let Some(mods) = crate::guard::mods::summary() {
        println!("{mods}");
    }
    served::say("fase", &["guardando"]);
    app.close();
    pz_jobs::kept::settle_now();
    served::say("fase", &["cerrado"]);
    match app.error.take() {
        Some(error) => Err(error),
        None => done,
    }
}

/// Leaves in `folder` all that can be asked of its world
/// ([`crate::served::describe`]).
pub fn describe(folder: &std::path::Path, launch: Launch) -> crate::failure::EngineResult<()> {
    let _retirement_boundary = HostRetirementBoundary;
    crate::guard::contain_faults();
    let mut app = headless_app(launch)?;
    app.boot()?;
    let done = served::describe::write(app.lua.as_mut().ok_or("no Lua")?, folder, &app.launch.game_dir);
    pz_jobs::kept::settle_now();
    done.map_err(|e| format!("describe: {e}").into())
}

struct Turns {
    folder: PathBuf,
    plan: Plan,
    orders: std::sync::mpsc::Receiver<Order>,
    stops: bool,
    saved: Instant,
    told: Instant,
    pulse: Pulse,
    open: bool,
    /// There was somebody in the last turn.
    company: bool,
    /// Somebody has played since the last [`tidy`].
    untidy: bool,
    /// The tables Lua had after the last [`sweep`].
    tables: usize,
    /// How many turns that took too long have been told.
    slow_ones: u32,
    saving: Option<Saving>,
}

/// The save that is being made.
struct Saving {
    number: u32,
    since: Instant,
    /// The databases have to be put apart for a copy.
    for_a_copy: bool,
}

/// Leaves the memory as small as it can be, now that nobody waits.
fn tidy() {
    sweep();
    pz_kahlua::gc::tighten();
    pz_jobs::memory::give_back();
}

/// Tables that only hold each other stay until somebody looks for them: with
/// people playing for days, that is when there are this many times those that
/// there were. It is felt, so it is once in many hours.
const TOO_MANY: usize = 3;

/// Lets go of the tables that nobody can reach.
fn sweep() {
    let (since, before) = (Instant::now(), pz_kahlua::gc::tables());
    let _ = pz_kahlua::gc::collect_tables();
    println!("Limpieza: {before} tablas, quedan {} ({} ms)", pz_kahlua::gc::tables(), since.elapsed().as_millis());
}

impl Turns {
    fn run(&mut self, app: &mut App) -> crate::failure::EngineResult<()> {
        let mut next = Instant::now();
        app.last_frame = next;
        while !self.stops {
            let started = Instant::now();
            crate::guard::times::of("lo demas", || app.turn());
            if let Some(error) = app.error.take() {
                return Err(error);
            }
            let playing = app.current_state() == Some("zombie.gameStates.IngameState");
            if playing && !self.open {
                if net::with_host(|_| ()).is_none() {
                    return Err(format!("El puerto {} está ocupado por otro programa", self.plan.port).into());
                }
                self.open = true;
                tidy();
                self.tables = pz_kahlua::gc::tables();
                crate::guard::times::start();
                self.saved = Instant::now();
                served::say("fase", &["abierto"]);
                pz_keeper::computer::keeps_pace();
            }
            if playing {
                self.obey(app);
                self.save_in_time(app);
                self.has_saved(app);
                self.untidy |= self.company;
                if self.untidy && !self.company && self.saving.is_none() {
                    self.untidy = false;
                    tidy();
                    self.tables = pz_kahlua::gc::tables();
                } else if pz_kahlua::gc::tables() > self.tables.max(50_000) * TOO_MANY && self.saving.is_none() {
                    sweep();
                    self.tables = pz_kahlua::gc::tables();
                }
            } else if let Some("zombie.gameStates.GameLoadingState" | "zombie.gameStates.LoadingQueueState") | None = app.current_state() {
                // The world loads in one go.
                continue;
            }
            let room = Duration::from_secs(1) / if net::waits_for_somebody() { EMPTY_TURNS } else { TURNS };
            self.pulse.count(started.elapsed(), room);
            // Somebody may have felt it: the log says why.
            if let Some(why) = crate::guard::times::end_of_turn(1000.0 / f64::from(TURNS)).filter(|_| self.slow_ones < SLOW_ONES) {
                self.slow_ones += 1;
                println!("Una vuelta de {why}");
            }
            self.tell(app);
            next += room;
            let now = Instant::now();
            if next > now {
                std::thread::sleep(next - now);
            } else {
                // What is late is not made up for in a hurry.
                next = now;
            }
        }
        Ok(())
    }

    fn obey(&mut self, app: &mut App) {
        let orders: Vec<Order> = self.orders.try_iter().chain(served::own_orders()).collect();
        for order in orders {
            let Some(lua) = app.lua.as_mut() else { return };
            match order {
                Order::Save => self.save(app, false),
                Order::Copy => self.save(app, true),
                Order::Stop => self.stops = true,
                Order::Say(text) => {
                    net::with_host(|h| h.announces(&text));
                }
                Order::Ban { name, why } => {
                    let file = self.folder.join(plan::BANNED);
                    let mut all = plan::names(&file);
                    if !plan::is_in(&all, &name) {
                        all.push(name.clone());
                        if let Err(e) = plan::whole(&file, (all.join("\n") + "\n").as_bytes()) {
                            eprintln!("{}: {e}", plan::BANNED);
                        }
                    }
                    self.read_again();
                    net::with_host(|h| h.dismisses(&name, &why));
                    served::say("vetado", &[&name]);
                }
                Order::Kick { name, why } => {
                    let done = net::with_host(|h| h.dismisses(&name, &why)).unwrap_or(false);
                    served::say("echado", &[&name, if done { "si" } else { "no" }]);
                }
                Order::Rule { name, value } => match served::rule_changes(lua, &name, &value) {
                    Some(now) => {
                        net::with_host(|h| h.rule_is(&name, &now));
                        served::say("regla", &[&name, &now]);
                    }
                    None => eprintln!("No hay ninguna regla que se llame {name}"),
                },
                Order::Again => self.read_again(),
            }
        }
    }

    fn read_again(&mut self) {
        match Plan::read(&self.folder) {
            Ok(plan) => {
                net::set_goes_on_empty(plan.goes_on_empty);
                net::with_host(|h| h.house.as_mut().map(|house| house.read_again(&plan)));
                self.plan = plan;
            }
            Err(e) => eprintln!("{}: {e}", plan::FILE),
        }
    }

    /// Every so often while somebody plays, and once after the last one goes.
    fn save_in_time(&mut self, app: &mut App) {
        let company = net::is_shared();
        let left = std::mem::replace(&mut self.company, company) && !company;
        let goes_on = company || self.plan.goes_on_empty;
        let every = Duration::from_secs(u64::from(self.plan.saves_every) * 60);
        if left || goes_on && self.saved.elapsed() >= every {
            self.save(app, false);
        }
    }

    /// Begins to save, a little in each turn.
    fn save(&mut self, app: &mut App, for_a_copy: bool) {
        let Some(world) = app.world.as_mut() else { return };
        let number = world.saves_gently(true);
        let saving = self.saving.get_or_insert(Saving { number, since: Instant::now(), for_a_copy });
        saving.number = number;
        saving.for_a_copy |= for_a_copy;
        self.saved = Instant::now();
    }

    /// Tells that it is saved, once it is.
    fn has_saved(&mut self, app: &mut App) {
        let (Some(world), Some(saving)) = (app.world.as_mut(), &self.saving) else { return };
        let Some(done) = world.has_saved(saving.number) else { return };
        match done {
            Ok(()) => served::say("guardado", &[&saving.since.elapsed().as_millis().to_string()]),
            Err(e) => eprintln!("El mundo no se ha podido guardar: {e}"),
        }
        if saving.for_a_copy {
            if let Err(e) = world.puts_databases_in(&self.folder.join(plan::APART)) {
                eprintln!("Las bases de datos no se han podido apartar para la copia: {e}");
            }
            served::say("copiable", &[]);
        }
        self.saving = None;
    }

    fn tell(&mut self, app: &App) {
        let since = self.told.elapsed();
        if since < TELL {
            return;
        }
        self.told = Instant::now();
        let p = std::mem::take(&mut self.pulse);
        let ms = |d: Duration| format!("{:.2}", d.as_secs_f64() * 1000.0);
        let time = pz_lua_api::bind_climate::shared_game_time();
        let time = time.borrow();
        let hour = time.time_of_day;
        served::say(
            "estado",
            &[
                "vueltas",
                &format!("{:.1}", f64::from(p.turns) / since.as_secs_f64()),
                "ms",
                &ms(p.time / p.turns.max(1)),
                "peor",
                &ms(p.worst),
                "tarde",
                &p.late.to_string(),
                "dia",
                &(time.world_age_hours() as u32 / 24 + 1).to_string(),
                "hora",
                &format!("{:02}:{:02}", hour as u32, (hour.fract() * 60.0) as u32),
                "zombis",
                &app.world.as_ref().map_or(0, |w| w.zombies.len()).to_string(),
                "parado",
                if net::waits_for_somebody() { "si" } else { "no" },
            ],
        );
        drop(time);
        for (name, ping, at) in net::with_host(|h| h.who_plays()).unwrap_or_default() {
            served::say("jugador", &[&name, &ping.map_or_else(|| "?".into(), |p| format!("{p:.0}")), &at.map_or_else(String::new, |(x, y)| format!("{x:.0},{y:.0}"))]);
        }
        served::say("todos", &[]);
    }
}

impl App {
    /// [`App::boot`] for who has no screen: neither images, nor texts drawn,
    /// nor the scripts of the client, as in the original's server.
    fn boot_server(&mut self) -> crate::failure::EngineResult<()> {
        let _collection_deferral = pz_kahlua::gc::defer_collection();
        progress::remember(&self.launch.cache_dir.join("arranque/tiempos.txt"));
        progress::begin("arranque", &BOOT);
        progress::step("archivos");
        let fs = Rc::new(RefCell::new(pz_fs::GameFs::new(&self.launch.game_dir)));
        fs.borrow_mut().set_cache_dir(&self.launch.cache_dir);
        crate::boot::load_default_mods(&mut fs.borrow_mut(), true);
        crate::guard::mods::these(crate::boot::named_mods(&mut fs.borrow_mut()));
        progress::step("guiones");
        pz_lua_api::bind_text::load_translator(&fs.borrow(), &self.core.borrow()).map_err(|e| format!("text init: {e}"))?;
        crate::boot::load_scripts(&self.launch.game_dir, &fs)?;
        progress::step("base");
        let mut lua = LuaManager::init(fs).map_err(|error| crate::failure::EngineError::lua("LuaManager.init", error))?;
        progress::step("lua");
        lua.load_dir_base("shared");
        pz_lua_api::bind_character_sim::load_zomboid_globals(lua.thread.globals());
        lua.trigger_event("OnGameBoot", &[]);
        self.lua = Some(lua);
        let r = self.init_states();
        progress::end();
        r
    }

    /// [`App::frame`] with nothing to see nor to hear.
    fn turn(&mut self) {
        keep_files(self.states.current_name());
        let Some(lua) = self.lua.as_mut() else { return };
        lua.thread.forgive.on = lua.thread.forgive.name_missing;
        let collection_deferral = pz_kahlua::gc::defer_collection();
        let now = Instant::now();
        let dt = now.duration_since(self.last_frame).as_secs_f32();
        self.last_frame = now;
        let multiplier = (dt * 30.0).clamp(0.0, 5.0);
        pz_lua_api::bind_climate::shared_game_time().borrow_mut().fps_multiplier = (dt * 60.0).min(5.0);
        pz_lua_api::global_objects::update_server(&mut lua.thread);
        pz_lua_api::global_objects::update_client(&mut lua.thread);
        pz_lua_api::bind_everyday_globals::deliver_commands(lua);
        if let Some(world) = self.world.as_mut() {
            let no_save = self.core.borrow().is_no_save();
            world.update_game_state(no_save, net::waits_for_somebody());
        }
        let mut cx = StateCx {
            lua: &mut *lua,
            launch: &self.launch,
            screen_w: 1920,
            screen_h: 1080,
            multiplier,
            time_delta: dt,
            world: &mut self.world,
            shutdown: false,
            error: &mut self.error,
            retired_models: &mut self.retired_models,
            gpu: None,
        };
        self.states.update(&mut cx);
        self.retired_models.drain(..).for_each(|mut models| models.clear());
        if let Some(world) = self.world.as_mut() {
            world.update_house_alarms(lua);
        }
        drop(collection_deferral);
        drain_retired_host_owners();
    }
}
