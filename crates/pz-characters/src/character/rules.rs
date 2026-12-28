//! What the rules of the characters ask of the sandbox options.

/// `SandboxOptions.instance`, as far as people, zombies and animals read
/// it. Taken once a frame: the rules ask for these for every zombie.
#[derive(Clone, Debug, PartialEq)]
pub struct SandboxRules {
    /// `ZombieLore.Speed`.
    pub lore_speed: i32,
    /// `ZombieLore.SprinterPercentage`.
    pub lore_sprinter_percentage: i32,
    /// `ZombieLore.Strength`.
    pub lore_strength: i32,
    /// `ZombieLore.Toughness`.
    pub lore_toughness: i32,
    /// `ZombieLore.Transmission`.
    pub lore_transmission: i32,
    /// `ZombieLore.Mortality`.
    pub lore_mortality: i32,
    /// `ZombieLore.Reanimate`.
    pub lore_reanimate: i32,
    /// `ZombieLore.Cognition`.
    pub lore_cognition: i32,
    /// `ZombieLore.DoorOpeningPercentage`.
    pub lore_door_opening_percentage: i32,
    /// `ZombieLore.CrawlUnderVehicle`.
    pub lore_crawl_under_vehicle: i32,
    /// `ZombieLore.Memory`.
    pub lore_memory: i32,
    /// `ZombieLore.Sight`.
    pub lore_sight: i32,
    /// `ZombieLore.Hearing`.
    pub lore_hearing: i32,
    /// `ZombieLore.SpottedLogic`.
    pub lore_spotted_logic: bool,
    /// `ZombieLore.ThumpNoChasing`.
    pub lore_thump_no_chasing: bool,
    /// `ZombieLore.ThumpOnConstruction`.
    pub lore_thump_on_construction: bool,
    /// `ZombieLore.ActiveOnly`.
    pub lore_active_only: i32,
    /// `ZombieLore.ZombiesDragDown`.
    pub lore_zombies_drag_down: bool,
    /// `ZombieLore.ZombiesCrawlersDragDown`.
    pub lore_zombies_crawlers_drag_down: bool,
    /// `ZombieLore.ZombiesFenceLunge`.
    pub lore_zombies_fence_lunge: bool,
    /// `ZombieLore.ZombiesArmorFactor`.
    pub lore_zombies_armor_factor: f64,
    /// `ZombieLore.ZombiesMaxDefense`.
    pub lore_zombies_max_defense: i32,
    /// `ZombieLore.ZombiesFallDamage`.
    pub lore_zombies_fall_damage: f64,
    /// `ZombieLore.DisableFakeDead`.
    pub lore_disable_fake_dead: i32,
    /// `MultiHitZombies`.
    pub multi_hit_zombies: bool,
    /// `AttackBlockMovements`.
    pub attack_block_movements: bool,
    /// `InjurySeverity`.
    pub injury_severity: i32,
    /// `BoneFracture`.
    pub bone_fracture: bool,
    /// `WoundInfectionFactor`.
    pub wound_infection_factor: f64,
    /// `RearVulnerability`.
    pub rear_vulnerability: i32,
    /// `MuscleStrainFactor`.
    pub muscle_strain_factor: f64,
    /// `EasyClimbing`.
    pub easy_climbing: bool,
    /// `DecayingCorpseHealthImpact`.
    pub decaying_corpse_health_impact: i32,
    /// `Nutrition`.
    pub nutrition_enabled: bool,
    /// `ClothingDegradation`.
    pub clothing_degradation: i32,
    /// `BloodLevel`.
    pub blood_level: i32,
    /// `FirearmUseDamageChance`.
    pub firearm_use_damage_chance: i32,
    /// `FirearmMoodleMultiplier`.
    pub firearm_moodle_multiplier: f64,
    /// `FirearmWeatherMultiplier`.
    pub firearm_weather_multiplier: f64,
    /// `FirearmHeadGearEffect`.
    pub firearm_head_gear_effect: bool,
    /// `FirearmJamMultiplier`.
    pub firearm_jam_multiplier: f64,
    /// `TimeSinceApo`.
    pub time_since_apo: i32,
    /// `DamageToPlayerFromHitByACar`.
    pub damage_to_player_from_hit_by_a_car: i32,
    /// `EndRegen`.
    pub endurance_regen: i32,
    /// `StatsDecrease`.
    pub stats_decrease: i32,
    /// `MultiplierConfig.GlobalToggle`.
    pub xp_multiplier_global_toggle: bool,
    /// `MultiplierConfig.Global`.
    pub xp_multiplier_global: f64,
}

impl SandboxRules {
    /// The defaults of the options themselves (no preset).
    pub const DEFAULT: SandboxRules = SandboxRules {
        lore_speed: 2,
        lore_sprinter_percentage: 33,
        lore_strength: 2,
        lore_toughness: 2,
        lore_transmission: 1,
        lore_mortality: 5,
        lore_reanimate: 3,
        lore_cognition: 3,
        lore_door_opening_percentage: 33,
        lore_crawl_under_vehicle: 5,
        lore_memory: 2,
        lore_sight: 2,
        lore_hearing: 2,
        lore_spotted_logic: true,
        lore_thump_no_chasing: false,
        lore_thump_on_construction: true,
        lore_active_only: 1,
        lore_zombies_drag_down: true,
        lore_zombies_crawlers_drag_down: false,
        lore_zombies_fence_lunge: true,
        lore_zombies_armor_factor: 2.0,
        lore_zombies_max_defense: 85,
        lore_zombies_fall_damage: 1.0,
        lore_disable_fake_dead: 1,
        multi_hit_zombies: false,
        attack_block_movements: true,
        injury_severity: 2,
        bone_fracture: true,
        wound_infection_factor: 0.0,
        rear_vulnerability: 3,
        muscle_strain_factor: 1.0,
        easy_climbing: false,
        decaying_corpse_health_impact: 3,
        nutrition_enabled: false,
        clothing_degradation: 3,
        blood_level: 3,
        firearm_use_damage_chance: 2,
        firearm_moodle_multiplier: 1.0,
        firearm_weather_multiplier: 1.0,
        firearm_head_gear_effect: true,
        firearm_jam_multiplier: 0.0,
        time_since_apo: 1,
        damage_to_player_from_hit_by_a_car: 1,
        endurance_regen: 3,
        stats_decrease: 3,
        xp_multiplier_global_toggle: true,
        xp_multiplier_global: 1.0,
    };

    /// Reads the options; one that is missing keeps its default.
    pub fn read(options: &impl SandboxSource) -> Self {
        let d = Self::DEFAULT;
        SandboxRules {
            lore_speed: options.int("ZombieLore.Speed").unwrap_or(d.lore_speed),
            lore_sprinter_percentage: options.int("ZombieLore.SprinterPercentage").unwrap_or(d.lore_sprinter_percentage),
            lore_strength: options.int("ZombieLore.Strength").unwrap_or(d.lore_strength),
            lore_toughness: options.int("ZombieLore.Toughness").unwrap_or(d.lore_toughness),
            lore_transmission: options.int("ZombieLore.Transmission").unwrap_or(d.lore_transmission),
            lore_mortality: options.int("ZombieLore.Mortality").unwrap_or(d.lore_mortality),
            lore_reanimate: options.int("ZombieLore.Reanimate").unwrap_or(d.lore_reanimate),
            lore_cognition: options.int("ZombieLore.Cognition").unwrap_or(d.lore_cognition),
            lore_door_opening_percentage: options.int("ZombieLore.DoorOpeningPercentage").unwrap_or(d.lore_door_opening_percentage),
            lore_crawl_under_vehicle: options.int("ZombieLore.CrawlUnderVehicle").unwrap_or(d.lore_crawl_under_vehicle),
            lore_memory: options.int("ZombieLore.Memory").unwrap_or(d.lore_memory),
            lore_sight: options.int("ZombieLore.Sight").unwrap_or(d.lore_sight),
            lore_hearing: options.int("ZombieLore.Hearing").unwrap_or(d.lore_hearing),
            lore_spotted_logic: options.boolean("ZombieLore.SpottedLogic").unwrap_or(d.lore_spotted_logic),
            lore_thump_no_chasing: options.boolean("ZombieLore.ThumpNoChasing").unwrap_or(d.lore_thump_no_chasing),
            lore_thump_on_construction: options.boolean("ZombieLore.ThumpOnConstruction").unwrap_or(d.lore_thump_on_construction),
            lore_active_only: options.int("ZombieLore.ActiveOnly").unwrap_or(d.lore_active_only),
            lore_zombies_drag_down: options.boolean("ZombieLore.ZombiesDragDown").unwrap_or(d.lore_zombies_drag_down),
            lore_zombies_crawlers_drag_down: options.boolean("ZombieLore.ZombiesCrawlersDragDown").unwrap_or(d.lore_zombies_crawlers_drag_down),
            lore_zombies_fence_lunge: options.boolean("ZombieLore.ZombiesFenceLunge").unwrap_or(d.lore_zombies_fence_lunge),
            lore_zombies_armor_factor: options.double("ZombieLore.ZombiesArmorFactor").unwrap_or(d.lore_zombies_armor_factor),
            lore_zombies_max_defense: options.int("ZombieLore.ZombiesMaxDefense").unwrap_or(d.lore_zombies_max_defense),
            lore_zombies_fall_damage: options.double("ZombieLore.ZombiesFallDamage").unwrap_or(d.lore_zombies_fall_damage),
            lore_disable_fake_dead: options.int("ZombieLore.DisableFakeDead").unwrap_or(d.lore_disable_fake_dead),
            multi_hit_zombies: options.boolean("MultiHitZombies").unwrap_or(d.multi_hit_zombies),
            attack_block_movements: options.boolean("AttackBlockMovements").unwrap_or(d.attack_block_movements),
            injury_severity: options.int("InjurySeverity").unwrap_or(d.injury_severity),
            bone_fracture: options.boolean("BoneFracture").unwrap_or(d.bone_fracture),
            wound_infection_factor: options.double("WoundInfectionFactor").unwrap_or(d.wound_infection_factor),
            rear_vulnerability: options.int("RearVulnerability").unwrap_or(d.rear_vulnerability),
            muscle_strain_factor: options.double("MuscleStrainFactor").unwrap_or(d.muscle_strain_factor),
            easy_climbing: options.boolean("EasyClimbing").unwrap_or(d.easy_climbing),
            decaying_corpse_health_impact: options.int("DecayingCorpseHealthImpact").unwrap_or(d.decaying_corpse_health_impact),
            nutrition_enabled: options.boolean("Nutrition").unwrap_or(d.nutrition_enabled),
            clothing_degradation: options.int("ClothingDegradation").unwrap_or(d.clothing_degradation),
            blood_level: options.int("BloodLevel").unwrap_or(d.blood_level),
            firearm_use_damage_chance: options.int("FirearmUseDamageChance").unwrap_or(d.firearm_use_damage_chance),
            firearm_moodle_multiplier: options.double("FirearmMoodleMultiplier").unwrap_or(d.firearm_moodle_multiplier),
            firearm_weather_multiplier: options.double("FirearmWeatherMultiplier").unwrap_or(d.firearm_weather_multiplier),
            firearm_head_gear_effect: options.boolean("FirearmHeadGearEffect").unwrap_or(d.firearm_head_gear_effect),
            firearm_jam_multiplier: options.double("FirearmJamMultiplier").unwrap_or(d.firearm_jam_multiplier),
            time_since_apo: options.int("TimeSinceApo").unwrap_or(d.time_since_apo),
            damage_to_player_from_hit_by_a_car: options.int("DamageToPlayerFromHitByACar").unwrap_or(d.damage_to_player_from_hit_by_a_car),
            endurance_regen: options.int("EndRegen").unwrap_or(d.endurance_regen),
            stats_decrease: options.int("StatsDecrease").unwrap_or(d.stats_decrease),
            xp_multiplier_global_toggle: options.boolean("MultiplierConfig.GlobalToggle").unwrap_or(d.xp_multiplier_global_toggle),
            xp_multiplier_global: options.double("MultiplierConfig.Global").unwrap_or(d.xp_multiplier_global),
        }
    }

    /// `getEnduranceRegenMultiplier()`.
    pub fn endurance_regen_multiplier(&self) -> f64 {
        match self.endurance_regen {
            1 => 1.8,
            2 => 1.3,
            4 => 0.7,
            5 => 0.4,
            _ => 1.0,
        }
    }

    /// `getStatsDecreaseMultiplier()`.
    pub fn stats_decrease_multiplier(&self) -> f64 {
        match self.stats_decrease {
            1 => 2.0,
            2 => 1.6,
            4 => 0.8,
            5 => 0.65,
            _ => 1.0,
        }
    }

    /// How much of the harm of being hit by a car a player takes.
    pub fn hit_by_a_car_multiplier(&self) -> f32 {
        match self.damage_to_player_from_hit_by_a_car {
            2 => 0.5,
            3 => 1.0,
            4 => 2.0,
            5 => 5.0,
            _ => 0.0,
        }
    }

    /// How much worse than usual wounds are.
    pub fn injury_severity_multiplier(&self) -> f32 {
        match self.injury_severity {
            1 => 0.5,
            3 => 1.5,
            _ => 1.0,
        }
    }
}

/// The options by name.
pub trait SandboxSource {
    fn int(&self, name: &str) -> Option<i32>;
    fn double(&self, name: &str) -> Option<f64>;
    fn boolean(&self, name: &str) -> Option<bool>;
}
