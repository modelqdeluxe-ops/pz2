//! `LuaEventManager` and `LuaHookManager`: the `Events` and `Hook`
//! tables scripts register callbacks on, and their triggering.

use pz_kahlua::vm::LuaClosure;
use pz_kahlua::gc::{traceable, TracePayload, TraceVisitor};
use pz_kahlua::{LuaResult, NativeCall, NativeFunction, TableRef, Thread, Value};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// Events registered at startup by `LuaEventManager.AddEvents`, in order.
pub const EVENT_NAMES: &[&str] = &[
    "OnGameBoot",
    "OnPreGameStart",
    "OnTick",
    "OnTickEvenPaused",
    "OnRenderUpdate",
    "OnFETick",
    "OnGameStart",
    "OnPreUIDraw",
    "OnPostUIDraw",
    "OnCharacterCollide",
    "OnKeyStartPressed",
    "OnKeyPressed",
    "OnContextKey",
    "OnObjectCollide",
    "OnNPCSurvivorUpdate",
    "OnPlayerUpdate",
    "OnZombieUpdate",
    "OnZombieCreate",
    "OnTriggerNPCEvent",
    "OnMultiTriggerNPCEvent",
    "OnLoadMapZones",
    "OnLoadedMapZones",
    "OnAddBuilding",
    "OnCreateLivingCharacter",
    "OnChallengeQuery",
    "OnClickedAnimalForContext",
    "OnFillInventoryObjectContextMenu",
    "OnPreFillInventoryObjectContextMenu",
    "OnFillWorldObjectContextMenu",
    "OnPreFillWorldObjectContextMenu",
    "OnRefreshInventoryWindowContainers",
    "OnGamepadConnect",
    "OnGamepadDisconnect",
    "OnJoypadActivate",
    "OnJoypadActivateUI",
    "OnJoypadBeforeDeactivate",
    "OnJoypadDeactivate",
    "OnJoypadBeforeReactivate",
    "OnJoypadReactivate",
    "OnJoypadRenderUI",
    "OnJoypadDebugRenderUIOptionSet",
    "OnMakeItem",
    "OnWeaponHitCharacter",
    "OnWeaponSwing",
    "OnWeaponHitTree",
    "OnWeaponHitXp",
    "OnWeaponSwingHitPoint",
    "OnPlayerAttackFinished",
    "OnLoginState",
    "OnLoginStateSuccess",
    "OnCharacterCreateStats",
    "OnLoadSoundBanks",
    "OnObjectLeftMouseButtonDown",
    "OnObjectLeftMouseButtonUp",
    "OnObjectRightMouseButtonDown",
    "OnObjectRightMouseButtonUp",
    "OnDoTileBuilding",
    "OnDoTileBuilding_Keyboard",
    "OnDoTileBuilding_Joypad",
    "RenderOpaqueObjectsInWorld",
    "OnConnectFailed",
    "OnConnected",
    "OnDisconnect",
    "OnConnectionStateChanged",
    "OnQRReceived",
    "OnGoogleAuthRequest",
    "OnScoreboardUpdate",
    "OnMouseMove",
    "OnMouseDown",
    "OnMouseUp",
    "OnRightMouseDown",
    "OnRightMouseUp",
    "OnMouseWheel",
    "OnNewSurvivorGroup",
    "OnPlayerSetSafehouse",
    "OnLoad",
    "AddXP",
    "LevelPerk",
    "LogLevelPerk",
    "OnSave",
    "OnMainMenuEnter",
    "OnGameStateEnter",
    "OnPreMapLoad",
    "OnPostFloorSquareDraw",
    "OnPostFloorLayerDraw",
    "OnPostTilesSquareDraw",
    "OnPostTileDraw",
    "OnPostWallSquareDraw",
    "OnPostCharactersSquareDraw",
    "OnCreateUI",
    "OnMapLoadCreateIsoObject",
    "OnCreateSurvivor",
    "OnCreatePlayer",
    "OnPlayerDeath",
    "OnZombieDead",
    "OnCharacterDeath",
    "OnCharacterMeet",
    "OnSpawnRegionsLoaded",
    "OnPostMapLoad",
    "OnAIStateExecute",
    "OnAIStateEnter",
    "OnAIStateExit",
    "OnAIStateChange",
    "OnPlayerMove",
    "OnInitWorld",
    "OnNewGame",
    "OnIsoThumpableLoad",
    "OnIsoThumpableSave",
    "ReuseGridsquare",
    "LoadGridsquare",
    "LoadChunk",
    "EveryOneMinute",
    "EveryTenMinutes",
    "EveryDays",
    "EveryHours",
    "OnDusk",
    "OnDawn",
    "OnEquipPrimary",
    "OnEquipSecondary",
    "OnClothingUpdated",
    "OnWeatherPeriodStart",
    "OnWeatherPeriodStage",
    "OnWeatherPeriodComplete",
    "OnWeatherPeriodStop",
    "OnRainStart",
    "OnRainStop",
    "OnAmbientSound",
    "OnWorldSound",
    "OnResetLua",
    "OnModsModified",
    "OnSeeNewRoom",
    "OnNewFire",
    "OnFillContainer",
    "OnChangeWeather",
    "OnRenderTick",
    "OnDestroyIsoThumpable",
    "OnPostSave",
    "OnResolutionChange",
    "OnWaterAmountChange",
    "OnClientCommand",
    "OnServerCommand",
    "OnProcessTransaction",
    "OnProcessAction",
    "OnContainerUpdate",
    "OnObjectAdded",
    "OnObjectAboutToBeRemoved",
    "onLoadModDataFromServer",
    "OnGameTimeLoaded",
    "OnCGlobalObjectSystemInit",
    "OnSGlobalObjectSystemInit",
    "OnWorldMessage",
    "OnKeyKeepPressed",
    "SendCustomModData",
    "ServerPinged",
    "OnServerStarted",
    "OnLoadedTileDefinitions",
    "OnPostRender",
    "DoSpecialTooltip",
    "OnCoopJoinFailed",
    "OnServerWorkshopItems",
    "OnVehicleDamageTexture",
    "OnCustomUIKey",
    "OnCustomUIKeyPressed",
    "OnCustomUIKeyReleased",
    "OnTileObjectAdded",
    "OnDeviceText",
    "OnRadioInteraction",
    "OnLoadRadioScripts",
    "OnAcceptInvite",
    "OnCoopServerMessage",
    "OnReceiveUserlog",
    "OnAdminMessage",
    "ReceiveFactionInvite",
    "AcceptedFactionInvite",
    "ReceiveSafehouseInvite",
    "AcceptedSafehouseInvite",
    "ViewTickets",
    "ViewBannedIPs",
    "ViewBannedSteamIDs",
    "SyncFaction",
    "SyncFactionServer",
    "RefreshCheats",
    "OnReceiveItemListNet",
    "OnMiniScoreboardUpdate",
    "OnSafehousesChanged",
    "OnWarUpdate",
    "RequestTrade",
    "AcceptedTrade",
    "RequestMedicalCheck",
    "AcceptedMedicalCheck",
    "TradingUIAddItem",
    "TradingUIRemoveItem",
    "TradingUIUpdateState",
    "OnGridBurnt",
    "OnPreDistributionMerge",
    "OnDistributionMerge",
    "OnPostDistributionMerge",
    "MngInvReceiveItems",
    "OnTileRemoved",
    "OnServerStartSaving",
    "OnServerFinishSaving",
    "OnMechanicActionDone",
    "OnClimateTick",
    "OnThunderEvent",
    "OnEnterVehicle",
    "OnSteamGameJoin",
    "OnTabAdded",
    "OnSetDefaultTab",
    "OnTabRemoved",
    "OnAddMessage",
    "SwitchChatStream",
    "OnChatWindowInit",
    "OnAlertMessage",
    "OnInitSeasons",
    "OnClimateTickDebug",
    "OnInitModdedWeatherStage",
    "OnUpdateModdedWeatherStage",
    "OnClimateManagerInit",
    "OnPressReloadButton",
    "OnPressRackButton",
    "OnPressWalkTo",
    "OnHitZombie",
    "OnBeingHitByZombie",
    "OnServerStatisticReceived",
    "OnDynamicMovableRecipe",
    "OnInitGlobalModData",
    "OnReceiveGlobalModData",
    "OnInitRecordedMedia",
    "onUpdateIcon",
    "preAddForageDefs",
    "preAddSkillDefs",
    "preAddZoneDefs",
    "preAddCatDefs",
    "preAddItemDefs",
    "onAddForageDefs",
    "onFillSearchIconContextMenu",
    "onItemFall",
    "OnTemplateTextInit",
    "OnPlayerGetDamage",
    "OnWeaponHitThumpable",
    "OnFishingActionMPUpdate",
    "OnThrowableExplode",
    "OnSourceWindowFileReload",
    "OnSpawnVehicleStart",
    "OnSpawnVehicleEnd",
    "OnMovingObjectCrop",
    "OnOverrideSearchManager",
    "OnSleepingTick",
    "OnRolesReceived",
    "OnNetworkUsersReceived",
    "OnServerCustomizationDataReceived",
    "OnDeadBodySpawn",
    "OnAnimalTracks",
    "OnItemFound",
    "SetDragItem",
    "OnSteamServerResponded",
    "OnSteamServerResponded2",
    "OnSteamServerFailedToRespond2",
    "OnSteamRulesRefreshComplete",
    "OnSteamRefreshInternetServers",
    "OptionControllerButtonStyleChanged",
    "OptionGamepadBindingPresetChanged",
];

/// Hooks registered by `LuaHookManager.AddEvents`.
pub const HOOK_NAMES: &[&str] = &[
    "AutoDrink",
    "UseItem",
    "Attack",
    "CalculateStats",
    "ContextualAction",
    "WeaponHitCharacter",
    "WeaponSwing",
    "WeaponSwingHitPoint",
];

mod paced;
pub use paced::frame_by_frame;
pub(crate) use paced::is_file_of_a_mod;
pub use paced::tell_if_slow;

#[derive(Default)]
pub struct Event {
    pub name: String,
    pub callbacks: Vec<Rc<LuaClosure>>,
    /// Of an event that fires on every frame: when each one is called.
    paced: paced::PacedList,
    /// Of an event of the clock: those still to be called this time.
    later: std::collections::VecDeque<Rc<LuaClosure>>,
}

impl TracePayload for Event {
    fn trace(&self, visitor: &mut TraceVisitor) {
        for callback in self.callbacks.iter().chain(paced::callbacks(&self.paced)).chain(&self.later) {
            visitor.closure(callback);
        }
    }

    fn detach(&mut self) -> Option<Box<dyn std::any::Any>> {
        Some(Box::new((
            std::mem::take(&mut self.callbacks),
            std::mem::take(&mut self.paced),
            std::mem::take(&mut self.later),
        )))
    }
}

// Each Add/Remove callable owns one capture backing allocation, whose
// physical Event Rc slot is counted independently of any other callable.
struct EventCapture {
    event: Rc<RefCell<Event>>,
}

impl TracePayload for EventCapture {
    fn trace(&self, visitor: &mut TraceVisitor) {
        visitor.owner(&self.event);
    }
}

fn add_callback(capture: &RefCell<EventCapture>, c: &mut NativeCall<'_>) -> LuaResult<usize> {
    let event = capture.borrow().event.clone();
    if let Value::Closure(callback) = c.arg(0) {
        event.borrow_mut().callbacks.push(callback);
    }
    Ok(0)
}

fn remove_callback(capture: &RefCell<EventCapture>, c: &mut NativeCall<'_>) -> LuaResult<usize> {
    let event = capture.borrow().event.clone();
    if let Value::Closure(callback) = c.arg(0) {
        let mut event = event.borrow_mut();
        // ArrayList.remove(Object): first equal element.
        if let Some(index) = event.callbacks.iter().position(|value| Rc::ptr_eq(value, &callback)) {
            event.callbacks.remove(index);
            event.paced.retain(|p| !p.is(&callback));
            event.later.retain(|value| !Rc::ptr_eq(value, &callback));
        }
    }
    Ok(0)
}

/// One event table family (`Events` or `Hook`).
/// The event and hook names the installed game registers, in order:
/// the `AddEvent("…")` calls in `LuaEventManager.AddEvents` and
/// `LuaHookManager.AddEvents`, read from `projectzomboid.jar`.
/// [`EVENT_NAMES`] and [`HOOK_NAMES`] are the same lists for runs without
/// an install (unit tests).
pub fn names_from_jar(jar: &pz_classfile::Jar) -> pz_classfile::Result<(Vec<String>, Vec<String>)> {
    let read = |class: &str| -> pz_classfile::Result<Vec<String>> {
        let cf = pz_classfile::load_class(jar, class)?;
        let mut names = Vec::new();
        for effect in pz_classfile::method_effects(&cf, "AddEvents")? {
            let pz_classfile::Effect::Call(pz_classfile::Value::Call { name, args, .. }) = effect else {
                continue;
            };
            if name != "AddEvent" {
                continue;
            }
            match args.first() {
                Some(pz_classfile::Value::Str(s)) => names.push(s.clone()),
                other => {
                    return Err(pz_classfile::Error::Unsupported(format!(
                        "{class}.AddEvents: AddEvent argument {other:?}"
                    )))
                }
            }
        }
        if names.is_empty() {
            return Err(pz_classfile::Error::Missing(format!("{class}.AddEvents")));
        }
        Ok(names)
    };
    Ok((read("zombie/Lua/LuaEventManager")?, read("zombie/Lua/LuaHookManager")?))
}

#[derive(Clone)]
pub struct EventManager {
    inner: Rc<RefCell<Registry>>,
    table: TableRef,
}

#[derive(Default)]
struct Registry {
    list: Vec<Rc<RefCell<Event>>>,
    map: HashMap<String, Rc<RefCell<Event>>>,
}

impl EventManager {
    /// `register(platform, env)`: create `env[global]` and add `names`.
    pub fn register(env: &TableRef, global: &str, names: &[&str]) -> Self {
        let table = TableRef::new();
        env.set_str(global, table.clone());
        let m = EventManager {
            inner: Rc::default(),
            table,
        };
        for n in names {
            m.add_event(n);
        }
        m
    }

    /// `AddEvent(name)`.
    pub fn add_event(&self, name: &str) -> Rc<RefCell<Event>> {
        if let Some(e) = self.inner.borrow().map.get(name) {
            return e.clone();
        }
        let e = traceable(Event {
            name: name.to_string(),
            ..Event::default()
        });
        {
            let mut r = self.inner.borrow_mut();
            r.list.push(e.clone());
            r.map.insert(name.to_string(), e.clone());
        }
        let t = TableRef::new();
        t.set_str(
            "Add",
            Value::Native(NativeFunction::new_traced_capture("Add", EventCapture { event: e.clone() }, add_callback)),
        );
        t.set_str(
            "Remove",
            Value::Native(NativeFunction::new_traced_capture("Remove", EventCapture { event: e.clone() }, remove_callback)),
        );
        self.table.set_str(name, t);
        e
    }

    /// `triggerEvent(name, params...)`. Unknown events are added (with a
    /// log line) like the original's `checkEvent`.
    pub fn trigger(&self, thread: &mut Thread, name: &str, params: &[Value]) -> bool {
        // Out of the `match`: its borrow would last until `add_event`.
        let known = self.inner.borrow().map.get(name).cloned();
        let e = match known {
            Some(e) => e,
            None => {
                (thread.out)(&format!("LuaEventManager: adding unknown event \"{name}\""));
                drop(self.add_event(name));
                return false;
            }
        };
        trigger_registered_event(thread, &e, params)
    }

    /// It will not be used again: lets go of what it was to call. The Lua
    /// functions `triggerEvent` and others hold it, in a way that the
    /// collector is not told of, and all the Lua it was of holds them.
    pub(crate) fn retire(&self) {
        let registry = std::mem::take(&mut *self.inner.borrow_mut());
        for event in &registry.list {
            let callbacks = event.try_borrow_mut().ok().and_then(|mut e| e.detach());
            drop(callbacks);
        }
    }

    pub fn callbacks(&self, name: &str) -> usize {
        self.inner
            .borrow()
            .map
            .get(name)
            .map_or(0, |e| e.borrow().callbacks.len())
    }
}

/// `PZ_HEADLESS_EVENTS=<ms>`: the functions of an event that take that long
/// are told of.
fn slow() -> Option<std::time::Duration> {
    static MOST: std::sync::OnceLock<Option<std::time::Duration>> = std::sync::OnceLock::new();
    *MOST.get_or_init(|| std::env::var("PZ_HEADLESS_EVENTS").ok()?.parse().ok().map(std::time::Duration::from_millis))
}

/// Trigger an already registered event without capturing its entire registry
/// in a native binding. The caller can trace this event's actual owning slot.
pub(crate) fn trigger_registered_event(
    thread: &mut Thread,
    e: &Rc<RefCell<Event>>,
    params: &[Value],
) -> bool {
    if e.borrow().callbacks.is_empty() {
        return false;
    }
    // Those left from the last time go first.
    while let Some(cb) = paced::next_of(e) {
        call(thread, e, &cb, params);
    }
    let spread = paced::is_spread(&e.borrow().name);
    // Event.trigger: index-based loop that tolerates callbacks removing
    // themselves during the call.
    let guest = crate::shared_world::is_guest();
    let mut n = 0;
    loop {
        let cb = match e.borrow().callbacks.get(n) {
            Some(cb) => cb.clone(),
            None => break,
        };
        if guest && crate::shared_world::is_for_the_host(&e.borrow().name, cb.prototype.file.as_deref()) {
            n += 1;
            continue;
        }
        if spread {
            e.borrow_mut().later.push_back(cb);
            n += 1;
            continue;
        }
        call(thread, e, &cb, params);
        if !e.borrow().callbacks.iter().any(|x| Rc::ptr_eq(x, &cb)) {
            continue;
        }
        n += 1;
    }
    true
}

/// One function of the event, if it is its turn.
fn call(thread: &mut Thread, e: &Rc<RefCell<Event>>, cb: &Rc<LuaClosure>, params: &[Value]) {
    let how = paced::call_of(&e.borrow().paced, cb);
    if matches!(how, paced::Call::Wait) {
        return;
    }
    let began = slow().map(|most| (most, std::time::Instant::now()));
    let mut run = |params: &[Value]| {
        if let Err((msg, trace)) = thread.pcall(&Value::Closure(cb.clone()), params) {
            (thread.log)(&format!(
                "{}\n{}",
                pz_kahlua::exec::java_value_of(&msg),
                trace
            ));
        }
    };
    if let paced::Call::Longer { time, tick } = how {
        let at = std::time::Instant::now();
        // `OnTick` says the number of the tick: each one has its own.
        let own = [Value::Num(tick)];
        let params = if matches!(params, [Value::Num(_)]) { &own } else { params };
        let ((), each_frame) = paced::with_time(time, || run(params));
        paced::called(&mut e.borrow_mut().paced, cb, at.elapsed().as_secs_f64() * 1000.0, each_frame);
    } else {
        run(params);
    }
    if let Some((_, took)) = began.map(|(most, at)| (most, at.elapsed())).filter(|(most, took)| took >= most) {
        let (file, line) = (cb.prototype.filename.as_deref().unwrap_or("?"), cb.prototype.lines.first().copied().unwrap_or(0));
        println!("{} took {} ms in {file}:{line}", e.borrow().name, took.as_millis());
    }
}

#[cfg(test)]
mod gc_tests;

#[cfg(test)]
mod paced_tests;

#[cfg(test)]
mod jar_name_tests {
    use super::{names_from_jar, EVENT_NAMES, HOOK_NAMES};

    /// With an install (`PZ_GAME_DIR`), the jar's lists hold the built-in
    /// ones in the same order; the jar may add newer events after them.
    #[test]
    fn jar_names_extend_the_built_in_lists() {
        let Ok(dir) = std::env::var("PZ_GAME_DIR") else {
            eprintln!("PZ_GAME_DIR not set; skipping");
            return;
        };
        let jar = pz_classfile::Jar::open(std::path::Path::new(&dir).join("projectzomboid.jar")).unwrap();
        let (events, hooks) = names_from_jar(&jar).unwrap();
        assert_eq!(hooks, HOOK_NAMES);
        assert!(events.len() >= EVENT_NAMES.len());
        assert_eq!(&events[..EVENT_NAMES.len()], EVENT_NAMES);
        // LuaManager registers the jar's names, newer ones included.
        let fs = std::rc::Rc::new(std::cell::RefCell::new(pz_fs::GameFs::new(&dir)));
        let mgr = crate::lua_manager::LuaManager::init(fs).unwrap();
        let table = match mgr.thread.globals().get_str("Events") {
            pz_kahlua::Value::Table(t) => t,
            _ => panic!("no Events table"),
        };
        for name in &events {
            assert!(matches!(table.get_str(name), pz_kahlua::Value::Table(_)), "{name}");
        }
    }

    #[test]
    fn a_jar_without_the_classes_is_an_error() {
        let mut zip = Vec::new();
        // An empty zip: just the end-of-central-directory record.
        zip.extend_from_slice(&[0x50, 0x4b, 0x05, 0x06]);
        zip.extend_from_slice(&[0; 18]);
        let jar = pz_classfile::Jar::from_bytes(zip).unwrap();
        assert!(names_from_jar(&jar).is_err());
    }
}

#[cfg(test)]
mod electricity_tests {
    use super::*;

    #[test]
    fn registered_electricity_event_adds_dispatches_and_removes_callback() {
        let env = TableRef::new();
        let mut thread = Thread::new(env.clone());
        pz_kahlua::stdlib::install(&mut thread, None).unwrap();
        let events = EventManager::register(&env, "Events", &["OnElectricityChanged"]);
        let script = pz_kahlua::stdlib::load_string(
            "calls = 0; callback = function(value) calls = calls + value end; Events.OnElectricityChanged.Add(callback)",
            Some("electricity-event"),
            env.clone(),
        ).unwrap();
        thread.pcall(&script, &[]).unwrap();
        assert_eq!(events.callbacks("OnElectricityChanged"), 1);
        assert!(events.trigger(&mut thread, "OnElectricityChanged", &[Value::Num(3.0)]));
        assert_eq!(env.get_str("calls").as_num(), Some(3.0));
        let remove = pz_kahlua::stdlib::load_string(
            "Events.OnElectricityChanged.Remove(callback)", Some("electricity-event-remove"), env.clone(),
        ).unwrap();
        thread.pcall(&remove, &[]).unwrap();
        assert_eq!(events.callbacks("OnElectricityChanged"), 0);
        assert!(!events.trigger(&mut thread, "OnElectricityChanged", &[Value::Num(3.0)]));
        assert_eq!(env.get_str("calls").as_num(), Some(3.0));
    }
}

#[cfg(test)]
mod unknown_event_tests {
    use super::*;

    /// A mod can trigger an event nobody registered: it is added, and those
    /// who listen to it from then on are called.
    #[test]
    fn an_unknown_event_is_added_the_first_time_it_is_triggered() {
        let env = TableRef::new();
        let mut thread = Thread::new(env.clone());
        let events = EventManager::register(&env, "Events", &[]);
        assert!(!events.trigger(&mut thread, "OnSomethingNew", &[]));
        assert!(matches!(events.table.get_str("OnSomethingNew"), Value::Table(_)));
        assert_eq!(events.callbacks("OnSomethingNew"), 0);
    }
}
