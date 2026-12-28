// Vela's homeworld Talos [2:146:8], Aurora. Astrophysics 13 supports
// the homeworld and seven colonies. Counts here are local to Talos.
const buildings = {
  metal_mine:28, crystal_mine:25, deuterium_synthesizer:23, solar_plant:28,
  fusion_reactor:12, metal_storage:12, crystal_storage:11, deuterium_tank:10,
  robotics_factory:10, shipyard:12, research_lab:12, nanite_factory:3,
  terraformer:3, missile_silo:6, alliance_depot:4, space_dock:5
};
const research = {
  energy_technology:14, laser_technology:12, ion_technology:8, hyperspace_technology:9,
  plasma_technology:9, combustion_drive:14, impulse_drive:11, hyperspace_drive:9,
  espionage_technology:13, computer_technology:13, astrophysics:13,
  intergalactic_research_network:4, graviton_technology:1, weapons_technology:14,
  shielding_technology:13, armour_technology:14
};
const ships = {
  small_cargo:420, large_cargo:286, light_fighter:1826, heavy_fighter:324, cruiser:214,
  battleship:138, battlecruiser:74, bomber:29, destroyer:32, deathstar:1, recycler:164,
  espionage_probe:126, colony_ship:2, salvager:18, surveyor:54, excavator:25, solar_satellite:132
};
const defences = {
  rocket_launcher:3240, light_laser:1640, heavy_laser:488, gauss_cannon:153,
  ion_cannon:192, plasma_turret:48, small_shield_dome:1, large_shield_dome:1
};

// game-economy/src/{tech,units}.rs: metal, crystal, deuterium, growth,
// required power and (only when different) its growth. Units have fixed costs.
export const prices = {
  metal_mine:[60,15,0,1.5], crystal_mine:[48,24,0,1.6],
  deuterium_synthesizer:[225,75,0,1.5], solar_plant:[75,30,0,1.5],
  fusion_reactor:[900,360,180,1.8], metal_storage:[1000,0,0,2],
  crystal_storage:[1000,500,0,2], deuterium_tank:[1000,1000,0,2],
  robotics_factory:[400,120,200,2], shipyard:[400,200,100,2],
  research_lab:[200,400,200,2], nanite_factory:[1000000,500000,100000,2],
  terraformer:[0,50000,100000,2,1000], missile_silo:[20000,20000,1000,2],
  alliance_depot:[20000,40000,0,2], space_dock:[200,0,50,5,50,2.5],

  energy_technology:[0,800,400,2], laser_technology:[200,100,0,2],
  ion_technology:[1000,300,100,2], hyperspace_technology:[0,4000,2000,2],
  plasma_technology:[2000,4000,1000,2], combustion_drive:[400,0,600,2],
  impulse_drive:[2000,4000,600,2], hyperspace_drive:[10000,20000,6000,2],
  espionage_technology:[200,1000,200,2], computer_technology:[0,400,600,2],
  astrophysics:[4000,8000,4000,1.75], intergalactic_research_network:[240000,400000,160000,2],
  graviton_technology:[0,0,0,3,300000], weapons_technology:[800,200,0,2],
  shielding_technology:[200,600,0,2], armour_technology:[1000,0,0,2],

  small_cargo:[2000,2000,0], large_cargo:[6000,6000,0],
  light_fighter:[3000,1000,0], heavy_fighter:[6000,4000,0],
  cruiser:[20000,7000,2000], battleship:[45000,15000,0],
  battlecruiser:[30000,40000,15000], bomber:[50000,25000,15000],
  destroyer:[60000,50000,15000], deathstar:[5000000,4000000,1000000],
  recycler:[10000,6000,2000], espionage_probe:[0,1000,0],
  colony_ship:[10000,20000,10000], salvager:[65000,35000,18000],
  surveyor:[8000,13000,4000], excavator:[3500,1500,800], solar_satellite:[0,2000,500],

  rocket_launcher:[2000,0,0], light_laser:[1500,500,0],
  heavy_laser:[6000,2000,0], gauss_cannon:[20000,15000,2000],
  ion_cannon:[5000,3000,0], plasma_turret:[50000,50000,30000],
  small_shield_dome:[10000,10000,0], large_shield_dome:[50000,50000,0]
};

// Embed alongside prices in the browser. Level is the *current* level.
export function priceAt(key, level) {
  if (!Object.hasOwn(prices,key) || !Number.isSafeInteger(level) || level < 0) {
    throw new RangeError('Invalid demo item or level');
  }
  const [m,c,d,growth=1,energy=0,powerGrowth=growth] = prices[key];
  const scale = growth ** level;
  return [m*scale,c*scale,d*scale,energy*(powerGrowth ** level)].map(Math.floor);
}

const rows = items => Object.fromEntries(Object.entries(items).map(([key,level]) =>
  [key,[level,...priceAt(key,level)]]));
export const formats = {
  buildings:['Buildings','building',rows(buildings)],
  research:['Research','tech',rows(research)],
  shipyard:['Shipyard','unit',rows(ships)],
  defences:['Defenses','unit',rows(defences)]
};

// Same full sliders as gameplay/settle.rs, no paid bonuses. Talos has
// a 38 °C maximum. Power is a capacity, not an hourly income.
export function production(buildings, research, ships, maxTemp) {
const speed = 2;
const output = level => level * 1.1 ** level;
const metal = output(buildings.metal_mine), crystal = output(buildings.crystal_mine);
const deut = output(buildings.deuterium_synthesizer), fusion = buildings.fusion_reactor;
const machines = Math.min(25, ships.excavator,
  buildings.metal_mine + buildings.crystal_mine + buildings.deuterium_synthesizer);
const supply = 20 * output(buildings.solar_plant) + ships.solar_satellite * Math.floor((maxTemp + 160)/6)
  + 30 * fusion * (1.05 + research.energy_technology * .01) ** fusion;
const demand = 10 * (metal + crystal + 2 * deut + machines);
const mining = speed * (1 + machines / 100) * Math.min(1, supply / demand);
return {supply:Math.floor(supply), surplus:Math.floor(supply-demand), rates:{
  metal:Math.floor(30 * speed + 30 * metal * mining),
  crystal:Math.floor(15 * speed + 20 * crystal * mining),
  deuterium:Math.floor(10 * deut * (1.28 - .002 * maxTemp) * mining - 10 * output(fusion)),
  energy:0, darkMatter:0
}};

}
const base = production(buildings,research,ships,38);
export const rates = base.rates;
export const stocks = {
  metal:8462510, crystal:5364190, deuterium:2487050,
  energy:base.surplus, darkMatter:12750
};
