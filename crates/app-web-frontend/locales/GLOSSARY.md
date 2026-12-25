# Glossary and rules for translators

One name for each thing, in all six languages (I18-010). The first table is checked by a test: a row with a key must
match the text of that key in every language. Change both together.

## How we speak to the player

One form of address per language, on every page, in every mail and SMS, also in legal and payment texts.

| Language | Form | Why |
|---|---|---|
| en-US | you | The source. Short, plain sentences. American spelling. |
| pt-PT | tu | A game among players. "Tu" is what games and social sites in Portugal use, and it keeps clear of Brazilian "você". |
| es-ES | tú | Usual in games and shops in Spain. Plural "vosotros" if ever needed. |
| fr-FR | vous | French browser games and services say "vous"; it also avoids many agreements in gender. |
| de-DE | du | Usual in games. Lower case "du", "dein". |
| it-IT | tu | Usual in games and apps. |

Do not guess the player's gender. pt "Sessão iniciada", not "Estás ligado"; es "Te damos la bienvenida", not "Bienvenido".

## Rules

- Translate the meaning as a player reads it on that page, not word for word. Short on buttons, tabs, table heads and menus:
  German and Portuguese may be at most about a third longer than English there.
- Keep every `{placeholder}` exactly. Move it where the sentence needs it. Never put an article, a preposition that
  contracts or an adjective that agrees next to a placeholder whose gender is not known: write "Relatório de batalha: {place}"
  or "{name}, nível {level}".
- A plural text is an object. en and de: `one`, `other`. pt, es, fr and it: `one`, `many`, `other`. `many` is used for whole
  millions and needs "de" where the language says "1 000 000 de pontos"; the text is "{count} de pontos", "{count} de puntos",
  "{count} de points", "{count} di punti".
- Numbers, dates, money and lists are written by the program. Do not write them into texts, except fixed ones such as
  "48 hours" and `1,000`, which follow the language: pt `1000`, es `1000`, fr `1 000`, de `1.000`, it `1000`;
  from five digits pt `10 000`, es `10.000`, fr `10 000`, de `10.000`, it `10.000`.
- Quotation marks: en “x”, pt “x”, es «x», fr « x » (with U+00A0 inside), de „x“, it «x».
- French: U+00A0 before `:` `;` `!` `?` `%` and inside « ». The apostrophe is ’ in French and Italian.
- Percent: en and pt and it `{percent}%`, es, fr and de `{percent} %` with U+00A0.
- `STOP` in SMS is a command word and stays `STOP`. SMS avoid letters that make them dearer: in `sms.*` use only
  `@£$¥èéùìòÇØøÅåÄäÖöÜüÑñÉßà` besides ASCII. Portuguese and French SMS are therefore worded without ã, õ, ç, á, ê, ô
  (for instance "Responde STOP para terminar").
- Names of the site and of companies stay: Universus, Matrix, Stripe, PayPal, Cloudflare, CSS, MCP, KB, PNG, WebP.
- pt-PT follows the spelling agreement of 1990 as used in Portugal: ação, direto, proteção, atividade, receção, but facto,
  contacto. Forms of Brazil are refused by a test. Say "a construir", never "construindo" after "estar".
- No names from other games or films for ships and items. The largest ship is a plain "battle station".

## Names that a test checks

| Key | en-US | pt-PT | es-ES | fr-FR | de-DE | it-IT |
|---|---|---|---|---|---|---|
| shell.resource.metal | Metal | Metal | Metal | Métal | Metall | Metallo |
| shell.resource.crystal | Crystal | Cristal | Cristal | Cristal | Kristall | Cristallo |
| shell.resource.deuterium | Deuterium | Deutério | Deuterio | Deutérium | Deuterium | Deuterio |
| shell.resource.energy | Energy | Energia | Energía | Énergie | Energie | Energia |
| shell.resource.dark_matter | Dark Matter | Matéria Negra | Materia Oscura | Matière noire | Dunkle Materie | Materia Oscura |
| gameplay.unit.small_cargo | Small cargo ship | Cargueiro pequeno | Nave de carga pequeña | Petit cargo | Kleiner Frachter | Cargo leggero |
| gameplay.unit.large_cargo | Large cargo ship | Cargueiro grande | Nave de carga grande | Grand cargo | Großer Frachter | Cargo pesante |
| gameplay.unit.light_fighter | Light fighter | Caça ligeiro | Caza ligero | Chasseur léger | Leichter Jäger | Caccia leggero |
| gameplay.unit.heavy_fighter | Heavy fighter | Caça pesado | Caza pesado | Chasseur lourd | Schwerer Jäger | Caccia pesante |
| gameplay.unit.cruiser | Cruiser | Cruzador | Crucero | Croiseur | Kreuzer | Incrociatore |
| gameplay.unit.battleship | Battleship | Couraçado | Acorazado | Cuirassé | Schlachtschiff | Corazzata |
| gameplay.unit.battlecruiser | Battlecruiser | Cruzador de batalha | Crucero de batalla | Croiseur de bataille | Schlachtkreuzer | Incrociatore da battaglia |
| gameplay.unit.bomber | Bomber | Bombardeiro | Bombardero | Bombardier | Bomber | Bombardiere |
| gameplay.unit.destroyer | Destroyer | Destruidor | Destructor | Destroyer | Zerstörer | Cacciatorpediniere |
| gameplay.unit.deathstar | Battle station | Estação de combate | Estación de combate | Station de combat | Kampfstation | Stazione da combattimento |
| gameplay.unit.recycler | Recycler | Reciclador | Reciclador | Recycleur | Recycler | Riciclatrice |
| gameplay.unit.espionage_probe | Espionage probe | Sonda de espionagem | Sonda de espionaje | Sonde d’espionnage | Spionagesonde | Sonda spia |
| gameplay.unit.colony_ship | Colony ship | Nave de colonização | Nave colonizadora | Vaisseau de colonisation | Kolonieschiff | Nave coloniale |
| gameplay.unit.solar_satellite | Solar satellite | Satélite solar | Satélite solar | Satellite solaire | Solarsatellit | Satellite solare |
| gameplay.unit.rocket_launcher | Rocket launcher | Lança-foguetes | Lanzacohetes | Lance-roquettes | Raketenwerfer | Lanciarazzi |
| gameplay.unit.light_laser | Light laser | Laser ligeiro | Láser ligero | Laser léger | Leichter Laser | Laser leggero |
| gameplay.unit.heavy_laser | Heavy laser | Laser pesado | Láser pesado | Laser lourd | Schwerer Laser | Laser pesante |
| gameplay.unit.gauss_cannon | Gauss cannon | Canhão de Gauss | Cañón de Gauss | Canon de Gauss | Gaußkanone | Cannone di Gauss |
| gameplay.unit.ion_cannon | Ion cannon | Canhão de iões | Cañón de iones | Canon à ions | Ionenkanone | Cannone ionico |
| gameplay.unit.plasma_turret | Plasma turret | Torreta de plasma | Torreta de plasma | Tourelle à plasma | Plasmageschütz | Torretta al plasma |
| gameplay.unit.small_shield_dome | Small shield dome | Cúpula de escudo pequena | Cúpula de escudo pequeña | Petit dôme de protection | Kleine Schildkuppel | Cupola scudo piccola |
| gameplay.unit.large_shield_dome | Large shield dome | Cúpula de escudo grande | Cúpula de escudo grande | Grand dôme de protection | Große Schildkuppel | Cupola scudo grande |
| gameplay.unit.anti_ballistic_missile | Interceptor missile | Míssil intercetor | Misil interceptor | Missile intercepteur | Abfangrakete | Missile intercettore |
| gameplay.unit.interplanetary_missile | Interplanetary missile | Míssil interplanetário | Misil interplanetario | Missile interplanétaire | Interplanetarrakete | Missile interplanetario |
| gameplay.building.metal_mine | Metal mine | Mina de metal | Mina de metal | Mine de métal | Metallmine | Miniera di metallo |
| gameplay.building.crystal_mine | Crystal mine | Mina de cristal | Mina de cristal | Mine de cristal | Kristallmine | Miniera di cristallo |
| gameplay.building.deuterium_synthesizer | Deuterium synthesizer | Sintetizador de deutério | Sintetizador de deuterio | Synthétiseur de deutérium | Deuterium-Synthesizer | Sintetizzatore di deuterio |
| gameplay.building.solar_plant | Solar plant | Central solar | Planta solar | Centrale solaire | Solarkraftwerk | Centrale solare |
| gameplay.building.fusion_reactor | Fusion reactor | Reator de fusão | Reactor de fusión | Réacteur à fusion | Fusionsreaktor | Reattore a fusione |
| gameplay.building.metal_storage | Metal storage | Armazém de metal | Almacén de metal | Entrepôt de métal | Metallspeicher | Deposito di metallo |
| gameplay.building.crystal_storage | Crystal storage | Armazém de cristal | Almacén de cristal | Entrepôt de cristal | Kristallspeicher | Deposito di cristallo |
| gameplay.building.deuterium_tank | Deuterium tank | Tanque de deutério | Tanque de deuterio | Réservoir de deutérium | Deuteriumtank | Serbatoio di deuterio |
| gameplay.building.robotics_factory | Robotics factory | Fábrica de robótica | Fábrica de robótica | Usine de robotique | Roboterfabrik | Fabbrica di robotica |
| gameplay.building.shipyard | Shipyard | Estaleiro | Astillero | Chantier spatial | Raumschiffwerft | Cantiere spaziale |
| gameplay.building.research_lab | Research laboratory | Laboratório de investigação | Laboratorio de investigación | Laboratoire de recherche | Forschungslabor | Laboratorio di ricerca |
| gameplay.building.nanite_factory | Nanite factory | Fábrica de nanites | Fábrica de nanitas | Usine de nanites | Nanitenfabrik | Fabbrica di naniti |
| gameplay.building.terraformer | Terraformer | Terraformador | Terraformador | Terraformeur | Terraformer | Terraformatore |
| gameplay.building.missile_silo | Missile silo | Silo de mísseis | Silo de misiles | Silo à missiles | Raketensilo | Silo missilistico |
| gameplay.building.alliance_depot | Alliance depot | Depósito da aliança | Depósito de la alianza | Dépôt d’alliance | Allianzdepot | Deposito dell’alleanza |
| gameplay.building.space_dock | Space dock | Doca espacial | Muelle espacial | Dock spatial | Raumdock | Bacino spaziale |
| gameplay.building.lunar_base | Lunar base | Base lunar | Base lunar | Base lunaire | Mondbasis | Base lunare |
| gameplay.building.sensor_phalanx | Sensor phalanx | Falange de sensores | Falange de sensores | Phalange de capteurs | Sensorphalanx | Falange di sensori |
| gameplay.building.jump_gate | Jump gate | Portal de salto | Puerta de salto | Porte de saut | Sprungtor | Portale di balzo |
| gameplay.tech.energy_technology | Energy technology | Tecnologia de energia | Tecnología energética | Technologie énergétique | Energietechnik | Tecnologia energetica |
| gameplay.tech.laser_technology | Laser technology | Tecnologia laser | Tecnología láser | Technologie laser | Lasertechnik | Tecnologia laser |
| gameplay.tech.ion_technology | Ion technology | Tecnologia de iões | Tecnología de iones | Technologie ionique | Ionentechnik | Tecnologia ionica |
| gameplay.tech.hyperspace_technology | Hyperspace technology | Tecnologia de hiperespaço | Tecnología de hiperespacio | Technologie hyperespace | Hyperraumtechnik | Tecnologia iperspaziale |
| gameplay.tech.plasma_technology | Plasma technology | Tecnologia de plasma | Tecnología de plasma | Technologie plasma | Plasmatechnik | Tecnologia al plasma |
| gameplay.tech.combustion_drive | Combustion drive | Motor de combustão | Motor de combustión | Réacteur à combustion | Verbrennungsantrieb | Propulsore a combustione |
| gameplay.tech.impulse_drive | Impulse drive | Motor de impulso | Motor de impulso | Réacteur à impulsion | Impulsantrieb | Propulsore a impulso |
| gameplay.tech.hyperspace_drive | Hyperspace drive | Motor de hiperespaço | Motor de hiperespacio | Propulsion hyperespace | Hyperraumantrieb | Propulsore iperspaziale |
| gameplay.tech.espionage_technology | Espionage technology | Tecnologia de espionagem | Tecnología de espionaje | Technologie d’espionnage | Spionagetechnik | Tecnologia di spionaggio |
| gameplay.tech.computer_technology | Computer technology | Tecnologia informática | Tecnología informática | Technologie informatique | Computertechnik | Tecnologia informatica |
| gameplay.tech.astrophysics | Astrophysics | Astrofísica | Astrofísica | Astrophysique | Astrophysik | Astrofisica |
| gameplay.tech.intergalactic_research_network | Intergalactic research network | Rede intergaláctica de investigação | Red intergaláctica de investigación | Réseau de recherche intergalactique | Intergalaktisches Forschungsnetz | Rete di ricerca intergalattica |
| gameplay.tech.graviton_technology | Graviton technology | Tecnologia de gravitões | Tecnología de gravitones | Technologie graviton | Gravitonentechnik | Tecnologia gravitonica |
| gameplay.tech.weapons_technology | Weapons technology | Tecnologia de armamento | Tecnología de armamento | Technologie d’armement | Waffentechnik | Tecnologia delle armi |
| gameplay.tech.shielding_technology | Shielding technology | Tecnologia de escudos | Tecnología de escudos | Technologie de bouclier | Schildtechnik | Tecnologia degli scudi |
| gameplay.tech.armour_technology | Armor technology | Tecnologia de blindagem | Tecnología de blindaje | Technologie de blindage | Panzerungstechnik | Tecnologia delle corazze |
| gameplay.mission.transport | Transport | Transporte | Transporte | Transport | Transport | Trasporto |
| gameplay.mission.deploy | Deploy | Estacionamento | Despliegue | Stationnement | Stationierung | Schieramento |
| gameplay.mission.attack | Attack | Ataque | Ataque | Attaque | Angriff | Attacco |
| gameplay.mission.espionage | Spy | Espionagem | Espionaje | Espionnage | Spionage | Spionaggio |
| gameplay.mission.harvest | Recycle | Reciclagem | Reciclaje | Recyclage | Recycling | Riciclaggio |
| gameplay.mission.colonize | Colonize | Colonização | Colonización | Colonisation | Kolonisierung | Colonizzazione |
| gameplay.mission.expedition | Expedition | Expedição | Expedición | Expédition | Expedition | Spedizione |
| gameplay.mission.destroy | Destroy moon | Destruição de lua | Destrucción de luna | Destruction de lune | Mondzerstörung | Distruzione di luna |
| gameplay.mission.acs_attack | Joint attack | Ataque conjunto | Ataque conjunto | Attaque groupée | Gemeinsamer Angriff | Attacco congiunto |
| gameplay.mission.acs_join | Joint attack | Ataque conjunto | Ataque conjunto | Attaque groupée | Gemeinsamer Angriff | Attacco congiunto |
| gameplay.mission.acs_defend | Defend ally | Defesa de aliado | Defensa de aliado | Défense d’allié | Verteidigungshilfe | Difesa di alleato |
| gameplay.mission.trade | Trade | Comércio | Comercio | Commerce | Handel | Commercio |
| gameplay.mission.treasury | Alliance treasury | Tesouro da aliança | Tesoro de la alianza | Trésor de l’alliance | Allianzkasse | Tesoreria dell’alleanza |
| gameplay.world.rocky | Rocky world | Mundo rochoso | Mundo rocoso | Monde rocheux | Felsenwelt | Mondo roccioso |
| gameplay.world.moon | Moon | Lua | Luna | Lune | Mond | Luna |
| gameplay.world.temperate | Temperate world | Mundo temperado | Mundo templado | Monde tempéré | Gemäßigte Welt | Mondo temperato |
| gameplay.world.jungle | Jungle world | Mundo de selva | Mundo selvático | Monde de jungle | Dschungelwelt | Mondo di giungla |
| gameplay.world.steppe | Steppe world | Mundo de estepe | Mundo de estepa | Monde de steppe | Steppenwelt | Mondo di steppa |
| gameplay.world.tundra | Tundra world | Mundo de tundra | Mundo de tundra | Monde de toundra | Tundrawelt | Mondo di tundra |
| gameplay.world.ocean | Ocean world | Mundo oceânico | Mundo oceánico | Monde océanique | Ozeanwelt | Mondo oceanico |
| gameplay.world.desert | Desert world | Mundo desértico | Mundo desértico | Monde désertique | Wüstenwelt | Mondo desertico |
| gameplay.world.ice | Ice world | Mundo de gelo | Mundo helado | Monde glacé | Eiswelt | Mondo ghiacciato |
| gameplay.world.gas_giant | Gas giant | Gigante gasoso | Gigante gaseoso | Géante gazeuse | Gasriese | Gigante gassoso |
| gameplay.world.ice_giant | Ice giant | Gigante de gelo | Gigante helado | Géante de glace | Eisriese | Gigante ghiacciato |
| gameplay.world.lava | Lava world | Mundo de lava | Mundo de lava | Monde de lave | Lavawelt | Mondo di lava |
| gameplay.world.sulfur | Sulfur world | Mundo de enxofre | Mundo de azufre | Monde de soufre | Schwefelwelt | Mondo di zolfo |
| gameplay.world.clouded | Cloud world | Mundo de nuvens | Mundo de nubes | Monde nuageux | Wolkenwelt | Mondo di nubi |
| gameplay.world.carbon | Carbon world | Mundo de carbono | Mundo de carbono | Monde de carbone | Kohlenstoffwelt | Mondo di carbonio |
| gameplay.world.haze | Haze world | Mundo de bruma | Mundo de bruma | Monde de brume | Dunstwelt | Mondo di foschia |
| gameplay.world.twilight | Twilight world | Mundo de penumbra | Mundo crepuscular | Monde crépusculaire | Zwielichtwelt | Mondo crepuscolare |
| gameplay.world.city | City world | Mundo-cidade | Mundo ciudad | Monde-cité | Stadtwelt | Mondo città |
| social.rank_name.founder | Founder | Fundador | Fundador | Fondateur | Gründer | Fondatore |
| social.rank_name.leader | Leader | Líder | Líder | Chef | Anführer | Leader |
| social.rank_name.officer | Officer | Oficial | Oficial | Officier | Offizier | Ufficiale |
| social.rank_name.member | Member | Membro | Miembro | Membre | Mitglied | Membro |
| social.rank_name.recruit | Recruit | Recruta | Recluta | Recrue | Rekrut | Recluta |
| commerce.item.officer_commander | Commander | Comandante | Comandante | Commandant | Kommandant | Comandante |
| commerce.item.officer_admiral | Admiral | Almirante | Almirante | Amiral | Admiral | Ammiraglio |
| commerce.item.officer_engineer | Engineer | Engenheiro | Ingeniero | Ingénieur | Ingenieur | Ingegnere |
| commerce.item.officer_geologist | Geologist | Geólogo | Geólogo | Géologue | Geologe | Geologo |
| commerce.item.officer_technocrat | Technocrat | Tecnocrata | Tecnócrata | Technocrate | Technokrat | Tecnocrate |
| page.overview | Overview | Visão geral | Resumen | Vue d’ensemble | Übersicht | Panoramica |
| page.buildings | Buildings | Edifícios | Edificios | Bâtiments | Gebäude | Edifici |
| page.research | Research | Investigação | Investigación | Recherche | Forschung | Ricerca |
| page.shipyard | Shipyard | Estaleiro | Astillero | Chantier spatial | Werft | Cantiere |
| page.defences | Defenses | Defesas | Defensas | Défenses | Verteidigung | Difese |
| page.fleet | Fleet | Frota | Flota | Flotte | Flotte | Flotta |
| page.galaxy | Galaxy | Galáxia | Galaxia | Galaxie | Galaxie | Galassia |
| page.moons | Moons | Luas | Lunas | Lunes | Monde | Lune |
| page.missiles | Missiles | Mísseis | Misiles | Missiles | Raketen | Missili |
| page.reports | Reports | Relatórios | Informes | Rapports | Berichte | Rapporti |
| page.vacation | Vacation | Férias | Vacaciones | Vacances | Urlaub | Vacanza |
| page.simulator | Simulator | Simulador | Simulador | Simulateur | Simulator | Simulatore |
| page.leaderboard | Leaderboard | Classificação | Clasificación | Classement | Rangliste | Classifica |
| page.messages | Messages | Mensagens | Mensajes | Messages | Nachrichten | Messaggi |
| page.notifications | Notifications | Notificações | Notificaciones | Notifications | Benachrichtigungen | Notifiche |
| page.chat | Chat | Chat | Chat | Chat | Chat | Chat |
| page.marketplace | Marketplace | Mercado | Mercado | Marché | Marktplatz | Mercato |
| page.achievements | Achievements | Conquistas | Logros | Succès | Erfolge | Traguardi |
| page.alliance | Alliance | Aliança | Alianza | Alliance | Allianz | Alleanza |
| page.alliance.treasury | Treasury | Tesouro | Tesoro | Trésor | Allianzkasse | Tesoreria |
| page.shop | Shop | Loja | Tienda | Boutique | Shop | Negozio |

## Other words

| en-US | pt-PT | es-ES | fr-FR | de-DE | it-IT |
|---|---|---|---|---|---|
| colony | colónia | colonia | colonie | Kolonie | colonia |
| level | nível | nivel | niveau | Stufe | livello |
| building field | campo de construção | campo de construcción | case de construction | Baufeld | campo edificabile |
| storage | armazenamento | almacenamiento | stockage | Lager | stoccaggio |
| queue | fila | cola | file d’attente | Warteschlange | coda |
| order (to build, to fly) | ordem | orden | ordre | Auftrag | ordine |
| order (in the shop) | encomenda | pedido | commande | Bestellung | ordine d’acquisto |
| technology | tecnologia | tecnología | technologie | Technologie | tecnologia |
| fleet slot | lugar de frota | espacio de flota | emplacement de flotte | Flottenplatz | slot flotta |
| to recall a fleet | chamar de volta | hacer regresar | rappeler | zurückrufen | richiamare |
| to hold (in orbit) | manter posição | mantener la posición | tenir la position | Position halten | mantenere la posizione |
| cargo | carga | carga | cargaison | Fracht | carico |
| debris field | campo de destroços | campo de escombros | champ de débris | Trümmerfeld | campo di detriti |
| loot | saque | botín | butin | Beute | bottino |
| battle report | relatório de batalha | informe de batalla | rapport de bataille | Kampfbericht | rapporto di battaglia |
| espionage report | relatório de espionagem | informe de espionaje | rapport d’espionnage | Spionagebericht | rapporto di spionaggio |
| hostile fleet | frota hostil | flota hostil | flotte hostile | feindliche Flotte | flotta ostile |
| expedition | expedição | expedición | expédition | Expedition | spedizione |
| deep space | espaço profundo | espacio profundo | espace lointain | tiefer Weltraum | spazio profondo |
| defense (a unit) | defesa | defensa | défense | Verteidigungsanlage | difesa |
| interceptor / to intercept | intercetor / intercetar | interceptor / interceptar | intercepteur / intercepter | Abfangrakete / abfangen | intercettore / intercettare |
| to dismiss, abandon a colony | abandonar | abandonar | abandonner | aufgeben | abbandonare |
| application (to an alliance) | candidatura | solicitud | candidature | Bewerbung | candidatura |
| invitation | convite | invitación | invitation | Einladung | invito |
| tag (of an alliance) | sigla | sigla | sigle | Kürzel | sigla |
| pact | pacto | pacto | pacte | Pakt | patto |
| circular | circular | circular | circulaire | Rundschreiben | circolare |
| points | pontos | puntos | points | Punkte | punti |
| place (in the ranking) | lugar | puesto | place | Platz | posto |
| badge | insígnia | insignia | insigne | Abzeichen | distintivo |
| season | temporada | temporada | saison | Saison | stagione |
| offer (on the market) | oferta | oferta | offre | Angebot | offerta |
| fee | taxa | comisión | frais | Gebühr | commissione |
| booster | potenciador | potenciador | booster | Booster | potenziamento |
| officer (in the shop) | oficial | oficial | officier | Offizier | ufficiale |
| cosmetics | cosméticos | cosméticos | cosmétiques | Kosmetik | oggetti estetici |
| skin | aspeto | aspecto | apparence | Aussehen | aspetto |
| gift | presente | regalo | cadeau | Geschenk | regalo |
| promotion code | código promocional | código promocional | code promotionnel | Aktionscode | codice promozionale |
| balance | saldo | saldo | solde | Guthaben | saldo |
| to credit | creditar | abonar | créditer | gutschreiben | accreditare |
| refund | reembolso | reembolso | remboursement | Erstattung | rimborso |
| disputed payment | pagamento contestado | pago impugnado | paiement contesté | angefochtene Zahlung | pagamento contestato |
| receipt | recibo | recibo | reçu | Zahlungsbeleg | ricevuta |
| terms of sale | condições de venda | condiciones de venta | conditions de vente | Verkaufsbedingungen | condizioni di vendita |
| terms of use | termos de utilização | condiciones de uso | conditions d’utilisation | Nutzungsbedingungen | condizioni d’uso |
| privacy policy | política de privacidade | política de privacidad | politique de confidentialité | Datenschutzerklärung | informativa sulla privacy |
| right to withdraw | direito de livre resolução | derecho de desistimiento | droit de rétractation | Widerrufsrecht | diritto di recesso |
| universe | universo | universo | univers | Universum | universo |
| maintenance | manutenção | mantenimiento | maintenance | Wartung | manutenzione |
| account | conta | cuenta | compte | Konto | account |
| username | nome de utilizador | nombre de usuario | nom d’utilisateur | Benutzername | nome utente |
| password | palavra-passe | contraseña | mot de passe | Passwort | password |
| email / email address | e-mail / endereço de e-mail | correo / dirección de correo | e-mail / adresse e-mail | E-Mail / E-Mail-Adresse | e-mail / indirizzo e-mail |
| to log in / login / to log out | iniciar sessão / início de sessão / terminar sessão | iniciar sesión / inicio de sesión / cerrar sesión | se connecter / connexion / se déconnecter | anmelden / Anmeldung / abmelden | accedere / accesso / uscire |
| two-step login | início de sessão em dois passos | inicio de sesión en dos pasos | connexion en deux étapes | Anmeldung in zwei Schritten | accesso in due passaggi |
| authenticator app | aplicação de autenticação | aplicación de autenticación | application d’authentification | Authenticator-App | app di autenticazione |
| backup code | código de reserva | código de reserva | code de secours | Ersatzcode | codice di riserva |
| provider (to log in, to pay) | fornecedor | proveedor | fournisseur (login), prestataire (payment) | Anbieter | fornitore |
| to link / unlink | associar / desassociar | vincular / desvincular | associer / dissocier | verknüpfen / Verknüpfung lösen | collegare / scollegare |
| token | token | token | jeton | Token | token |
| permission | permissão | permiso | autorisation | Berechtigung | permesso |
| to revoke | revogar | revocar | révoquer | widerrufen | revocare |
| notification | notificação | notificación | notification | Benachrichtigung | notifica |
| SMS, text message | SMS | SMS | SMS | SMS | SMS |
| ban / to ban | banimento / banir | suspensión / suspender | bannissement / bannir | Sperre / sperren | ban / bandire |
| appeal | recurso | recurso | recours | Einspruch | ricorso |
| to block a player | bloquear | bloquear | bloquer | blockieren | bloccare |
| to report a player | denunciar | denunciar | signaler | melden | segnalare |
| staff | equipa | equipo | équipe | Team | staff |
| moderator | moderador | moderador | modérateur | Moderator | moderatore |
| operator of the site | operador | operador | exploitant | Betreiber | gestore |
| restricted account | conta limitada | cuenta limitada | compte limité | eingeschränktes Konto | account limitato |
| to erase an account | apagar | suprimir | effacer | löschen | eliminare |
| to cancel | cancelar | cancelar | annuler | abbrechen, stornieren (purchase) | annullare |
| advertisement | publicidade | publicidad | publicité | Anzeige, Werbung | pubblicità |
| assistant (AI) | assistente | asistente | assistant | Assistent | assistente |
| app (connected) | aplicação | aplicación | application | App | app |
| computer player, bot | bot | bot | bot | Bot | bot |

## Words for the admin site

The staff site uses the same words as above, and these. Ships, buildings, technologies, missions and
notifications take their names there from the texts of the player site.

| en-US | pt-PT | es-ES | fr-FR | de-DE | it-IT |
|---|---|---|---|---|---|
| role | função | rol | rôle | Rolle | ruolo |
| game master | mestre de jogo | director de juego | maître de jeu | Spielleiter | master di gioco |
| senior (game master, moderator) | principal | principal | principal | leitend | capo |
| auditor | auditor | auditor | auditeur | Prüfer | revisore |
| appeal, as a heading | recursos de banimentos | recursos de suspensiones | recours | Einsprüche | ricorsi |
| permission | permissão | permiso | autorisation | Berechtigung | permesso |
| scope (universes a role covers) | âmbito | ámbito | périmètre | Geltungsbereich | ambito |
| approval by a second person | aprovação por uma segunda pessoa | aprobación por otra persona | approbation par une seconde personne | Freigabe durch eine zweite Person | approvazione di una seconda persona |
| to approve / refuse | aprovar / recusar | aprobar / rechazar | approuver / refuser | freigeben / ablehnen | approvare / rifiutare |
| audit log | registo de auditoria | registro de auditoría | journal d’audit | Prüfprotokoll | registro di controllo |
| case | caso | caso | dossier | Fall | caso |
| finding (of a check) | indício | indicio | constat | Auffälligkeit | riscontro |
| evidence | provas | pruebas | preuves | Belege | prove |
| warning | aviso | advertencia | avertissement | Verwarnung | avvertimento |
| mute | silenciamento | silencio | mise en sourdine | Stummschaltung | silenziamento |
| legal hold | conservação legal | retención legal | conservation légale | gesetzliche Aufbewahrung | conservazione legale |
| retention period | prazo de conservação | plazo de conservación | durée de conservation | Aufbewahrungsfrist | periodo di conservazione |
| export of data | exportação de dados | exportación de datos | export de données | Datenexport | esportazione dei dati |
| setting | definição | ajuste | réglage | Einstellung | impostazione |
| campaign (ads) | campanha | campaña | campagne | Kampagne | campagna |
| shard | partição | partición | partition | Shard | partizione |
| merge of universes | fusão de universos | fusión de universos | fusion d’univers | Zusammenlegung von Universen | fusione di universi |
| dry run | simulação | simulación | essai à blanc | Probelauf | prova a vuoto |
| message that could not be delivered | mensagem não entregue | mensaje no entregado | message non remis | nicht zustellbare Nachricht | messaggio non consegnato |
| service token | token de serviço | token de servicio | jeton de service | Dienst-Token | token di servizio |
| step-up confirmation | nova confirmação de identidade | nueva confirmación de identidad | nouvelle confirmation d’identité | erneute Bestätigung der Identität | nuova conferma dell’identità |
| allowlist | lista de permitidos | lista de permitidos | liste d’autorisation | Zulassungsliste | elenco consentiti |
