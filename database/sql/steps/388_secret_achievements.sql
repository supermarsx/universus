-- Keep even the translations of locked achievements out of the public bundle.
ALTER TABLE achievements
    ADD COLUMN IF NOT EXISTS translations JSONB NOT NULL DEFAULT '{}' CHECK (jsonb_typeof(translations) = 'object'),
    ADD COLUMN IF NOT EXISTS art TEXT;

UPDATE achievements SET translations = '{"en-US":{"name":"The Long Silence","description":"Complete an expedition that holds for 48 hours."},"de-DE":{"name":"Die lange Stille","description":"Schließe eine Expedition ab, die 48 Stunden vor Ort bleibt."},"es-ES":{"name":"El largo silencio","description":"Completa una expedición con una estancia de 48 horas."},"fr-FR":{"name":"Le long silence","description":"Accomplir une expédition qui reste 48 heures sur place."},"it-IT":{"name":"Il lungo silenzio","description":"Completa una spedizione con una permanenza di 48 ore."},"pt-PT":{"name":"O longo silêncio","description":"Conclui uma expedição que fique 48 horas no local."}}'::jsonb
WHERE code = 'secret_expedition' AND translations = '{}';

-- Existing statistics are awarded through the normal event worker, including
-- its once-only grant ledger. Nothing is granted by the migration itself.
CREATE TEMPORARY TABLE hidden_goals ON COMMIT DROP AS
SELECT rule.*, translations -> 'en-US' ->> 'name' AS name,
       translations -> 'en-US' ->> 'description' AS description
FROM (VALUES
    (1,'vault_01','fleet_commander','fleets_sent',42,'exploration',20,'unit_time',
     '{"en-US":{"name":"Departure Lounge","description":"Send 42 fleets."},"de-DE":{"name":"Abflughalle","description":"42 Flotten entsenden."},"es-ES":{"name":"Salle d’embarquement","description":"Enviar 42 flotas."},"fr-FR":{"name":"Sala de embarque","description":"Envoyer 42 flottes."},"it-IT":{"name":"Sala d’imbarco","description":"Invia 42 flotte."},"pt-PT":{"name":"Sala de embarque","description":"Enviar 42 frotas."}}'::jsonb),
    (2,'vault_02','deep_space_veteran','expeditions_completed',64,'exploration',45,'research_time',
     '{"en-US":{"name":"Beyond the Last Buoy","description":"Complete 64 expeditions."},"de-DE":{"name":"Hinter der letzten Boje","description":"64 Expeditionen abschließen."},"es-ES":{"name":"Au-delà de la dernière balise","description":"Completar 64 expediciones."},"fr-FR":{"name":"Más allá de la última baliza","description":"Terminer 64 expéditions."},"it-IT":{"name":"Oltre l’ultima boa","description":"Completa 64 spedizioni."},"pt-PT":{"name":"Para lá da última boia","description":"Concluir 64 expedições."}}'::jsonb),
    (3,'vault_03','secret_expedition','long_expeditions',3,'exploration',60,'deuterium',
     '{"en-US":{"name":"Three Nights Without Stars","description":"Complete three expeditions with a 48-hour hold each."},"de-DE":{"name":"Drei Nächte ohne Sterne","description":"Schließe drei Expeditionen mit je 48 Stunden Haltezeit ab."},"es-ES":{"name":"Trois nuits sans étoiles","description":"Terminer trois expéditions avec un séjour de 48 heures chacune."},"fr-FR":{"name":"Tres noches sin estrellas","description":"Completa tres expediciones con una estancia de 48 horas cada una."},"it-IT":{"name":"Tre notti senza stelle","description":"Completa tre spedizioni con una permanenza di 48 ore ciascuna."},"pt-PT":{"name":"Três noites sem estrelas","description":"Conclui três expedições com uma permanência de 48 horas cada."}}'::jsonb),
    (4,'vault_04','spymaster','espionage_successes',101,'exploration',40,'crystal',
     '{"en-US":{"name":"The Hundred and First File","description":"Obtain 101 espionage reports."},"de-DE":{"name":"Akte 101","description":"101 Spionageberichte erhalten."},"es-ES":{"name":"Le dossier 101","description":"Obtener 101 informes de espionaje."},"fr-FR":{"name":"El expediente 101","description":"Obtenir 101 rapports d’espionnage."},"it-IT":{"name":"Il fascicolo 101","description":"Ottieni 101 rapporti di spionaggio."},"pt-PT":{"name":"O processo 101","description":"Obter 101 relatórios de espionagem."}}'::jsonb),
    (5,'vault_05','moonrise','moons_gained',2,'exploration',45,'building_time',
     '{"en-US":{"name":"Twin Eclipses","description":"Gain two moons."},"de-DE":{"name":"Zwillingsfinsternisse","description":"Erhalte zwei Monde."},"es-ES":{"name":"Éclipses jumelles","description":"Obtenir deux lunes."},"fr-FR":{"name":"Eclipses gemelos","description":"Consigue dos lunas."},"it-IT":{"name":"Eclissi gemelle","description":"Ottieni due lune."},"pt-PT":{"name":"Eclipses gémeos","description":"Obtém duas luas."}}'::jsonb),
    (6,'vault_06','million_metal','metal_produced',3141592,'economy',25,'metal',
     '{"en-US":{"name":"Orbital Foundry","description":"Produce 3,141,592 metal."},"de-DE":{"name":"Gießerei im Orbit","description":"3.141.592 Metall erzeugen."},"es-ES":{"name":"Fonderie orbitale","description":"Producir 3 141 592 de metal."},"fr-FR":{"name":"Fundición orbital","description":"Produire 3 141 592 de métal."},"it-IT":{"name":"Fonderia orbitale","description":"Produci 3.141.592 di metallo."},"pt-PT":{"name":"Fundição orbital","description":"Produzir 3 141 592 de metal."}}'::jsonb),
    (7,'vault_07','crystal_cutter','crystal_produced',2718281,'economy',25,'crystal',
     '{"en-US":{"name":"Exponential Growth","description":"Produce 2,718,281 crystal."},"de-DE":{"name":"Exponentielles Wachstum","description":"2.718.281 Kristall erzeugen."},"es-ES":{"name":"Croissance exponentielle","description":"Producir 2 718 281 de cristal."},"fr-FR":{"name":"Crecimiento exponencial","description":"Produire 2 718 281 de cristal."},"it-IT":{"name":"Crescita esponenziale","description":"Produci 2.718.281 di cristallo."},"pt-PT":{"name":"Crescimento exponencial","description":"Produzir 2 718 281 de cristal."}}'::jsonb),
    (8,'vault_08','deuterium_refiner','deuterium_produced',1234567,'economy',25,'deuterium',
     '{"en-US":{"name":"Ignition Sequence","description":"Produce 1,234,567 deuterium."},"de-DE":{"name":"Zündsequenz","description":"1.234.567 Deuterium erzeugen."},"es-ES":{"name":"Séquence d’allumage","description":"Producir 1 234 567 de deuterio."},"fr-FR":{"name":"Secuencia de encendido","description":"Produire 1 234 567 de deutérium."},"it-IT":{"name":"Sequenza di accensione","description":"Produci 1.234.567 di deuterio."},"pt-PT":{"name":"Sequência de ignição","description":"Produzir 1 234 567 de deutério."}}'::jsonb),
    (9,'vault_09','architect','highest_building_level',23,'economy',40,'building_time',
     '{"en-US":{"name":"Above the Clouds","description":"Raise a building to level 23."},"de-DE":{"name":"Über den Wolken","description":"Gebäude auf Stufe 23 ausbauen."},"es-ES":{"name":"Au-dessus des nuages","description":"Subir un edificio al nivel 23."},"fr-FR":{"name":"Sobre las nubes","description":"Monter un bâtiment au niveau 23."},"it-IT":{"name":"Sopra le nuvole","description":"Porta un edificio al livello 23."},"pt-PT":{"name":"Acima das nuvens","description":"Elevar um edifício ao nível 23."}}'::jsonb),
    (10,'vault_10','scholar','highest_research_level',14,'economy',45,'research_time',
     '{"en-US":{"name":"Peer Review","description":"Reach level 14 in a technology."},"de-DE":{"name":"Fachgutachten","description":"Technologie auf Stufe 14 erforschen."},"es-ES":{"name":"Évaluation par les pairs","description":"Investigar una tecnología hasta el nivel 14."},"fr-FR":{"name":"Revisión por pares","description":"Atteindre le niveau 14 dans une technologie."},"it-IT":{"name":"Revisione tra pari","description":"Porta una tecnologia al livello 14."},"pt-PT":{"name":"Revisão por pares","description":"Atingir o nível 14 numa tecnologia."}}'::jsonb),
    (11,'vault_11','shipwright','units_built',2048,'economy',25,'unit_time',
     '{"en-US":{"name":"Night Shift","description":"Build 2,048 units."},"de-DE":{"name":"Nachtschicht","description":"2.048 Einheiten bauen."},"es-ES":{"name":"Équipe de nuit","description":"Construir 2 048 unidades."},"fr-FR":{"name":"Turno de noche","description":"Construire 2 048 unités."},"it-IT":{"name":"Turno di notte","description":"Costruisci 2.048 unità."},"pt-PT":{"name":"Turno da noite","description":"Construir 2 048 unidades."}}'::jsonb),
    (12,'vault_12','merchant','trades_completed',13,'economy',20,'deuterium',
     '{"en-US":{"name":"Lucky Thirteen","description":"Complete 13 trades."},"de-DE":{"name":"Glückszahl dreizehn","description":"13 Handelsgeschäfte abschließen."},"es-ES":{"name":"Treize porte-bonheur","description":"Completar 13 intercambios."},"fr-FR":{"name":"Trece de la suerte","description":"Conclure 13 échanges."},"it-IT":{"name":"Tredici fortunato","description":"Completa 13 scambi."},"pt-PT":{"name":"Treze da sorte","description":"Concluir 13 trocas."}}'::jsonb),
    (13,'vault_13','first_victory','battles_won',144,'combat',60,'unit_time',
     '{"en-US":{"name":"Twelve Squadrons of Twelve","description":"Win 144 battles."},"de-DE":{"name":"Zwölf Staffeln zu zwölf","description":"144 Schlachten gewinnen."},"es-ES":{"name":"Douze escadrons de douze","description":"Ganar 144 batallas."},"fr-FR":{"name":"Doce escuadrones de doce","description":"Gagner 144 batailles."},"it-IT":{"name":"Dodici squadriglie da dodici","description":"Vinci 144 battaglie."},"pt-PT":{"name":"Doze esquadrões de doze","description":"Vencer 144 batalhas."}}'::jsonb),
    (14,'vault_14','iron_wall','defences_won',21,'combat',45,'energy',
     '{"en-US":{"name":"The Gate Holds","description":"Win 21 defensive battles."},"de-DE":{"name":"Das Tor hält stand","description":"21 Angriffe abwehren."},"es-ES":{"name":"La porte tient bon","description":"Ganar 21 defensas."},"fr-FR":{"name":"La puerta resiste","description":"Repousser 21 attaques."},"it-IT":{"name":"Il portale resiste","description":"Respingi 21 attacchi."},"pt-PT":{"name":"O portão resiste","description":"Vencer 21 defesas."}}'::jsonb),
    (15,'vault_15','first_war_won','alliance_wars_won',3,'social',45,'metal',
     '{"en-US":{"name":"Three Seals on the Treaty","description":"Win 3 alliance wars."},"de-DE":{"name":"Drei Siegel auf dem Vertrag","description":"3 Allianzkriege gewinnen."},"es-ES":{"name":"Trois sceaux sur le traité","description":"Ganar 3 guerras de alianzas."},"fr-FR":{"name":"Tres sellos en el tratado","description":"Gagner 3 guerres d’alliance."},"it-IT":{"name":"Tre sigilli sul trattato","description":"Vinci 3 guerre tra alleanze."},"pt-PT":{"name":"Três selos no tratado","description":"Vencer 3 guerras de alianças."}}'::jsonb)
) AS rule(position,code,art,stat,threshold,category,points,effect,translations);

INSERT INTO rewards (code,name,description,reward_type,value,effect,duration_hours)
SELECT code,name,description,'booster',CASE WHEN points >= 40 THEN 5 ELSE 3 END,
       effect,CASE WHEN points >= 60 THEN 12 WHEN points >= 40 THEN 8 ELSE 4 END
FROM hidden_goals ORDER BY position
ON CONFLICT (code) DO NOTHING;

INSERT INTO achievements (code,name,description,points,reward_id,is_secret,
                          category,tier,stat,threshold,sort_order,translations,art)
SELECT g.code,g.name,g.description,g.points,r.id,TRUE,g.category,
       CASE WHEN g.points >= 60 THEN 'platinum' WHEN g.points >= 40 THEN 'gold' ELSE 'silver' END,
       g.stat,g.threshold,1300 + g.position,g.translations,g.art
FROM hidden_goals AS g JOIN rewards AS r ON r.code = g.code
ORDER BY g.position
ON CONFLICT (code) DO NOTHING;
