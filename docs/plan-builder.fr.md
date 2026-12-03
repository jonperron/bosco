# Constructeur de plan (module career)

Le constructeur de plan transforme une analyse d'écarts en plan enregistré
pour une personne : compétences à développer, formations et un point d'ordre
du jour de 1:1. La première partie est le guide des écrans,
le reste est la référence de l'API. Seul le manager
actuel de la personne l'utilise (404 sinon). Voir aussi le
[plan de formation](training-plan.fr.md).

## Utiliser les écrans

L'entrée « Construire un plan » du menu n'apparaît que si le module career
est activé. Choisissez une de vos personnes, puis suivez quatre étapes. Un
bouton « Construire un plan » sur l'onglet Plan de formation de la personne
ouvre le constructeur pour elle ; le plan de formation se recharge après un
enregistrement.

1. Personne et objectif : le formulaire de parcours (parcours, niveau actuel,
   niveau visé obligatoire, date visée). Suivant le garde dans le
   constructeur, n'enregistre rien, puis mesure l'écart.
2. Analyse des écarts : par compétence, niveau auto, niveau manager, niveau
   attendu à la cible et écart (« Au niveau », « +1 niveau », « +n niveaux »).
   Les lignes où les niveaux auto et manager diffèrent d'au moins 1 sont
   surlignées : « parlez-en avant de choisir ». Une ligne sans évaluation ou
   sans niveau attendu dit pourquoi elle ne peut pas être choisie. « Évaluer »
   sur une ligne : saisissez le niveau auto (ce que dit la personne) et le
   vôtre (1 à 5) ; cela remplace la dernière évaluation, datée d'aujourd'hui,
   et l'écart se recharge (chaque évaluation est enregistrée aussitôt).
3. Choisir les compétences à développer : une case à cocher seulement sur les
   lignes à écart positif, 4 au plus (les autres sont désactivées à la limite).
   Les autres lignes disent pourquoi (au niveau, non évaluée, pas de niveau
   attendu). Un message s'affiche si rien ne peut être choisi.
4. Valider en 1:1 : les compétences choisies (actuel -> cible) et un point
   d'ordre du jour prérempli, modifiable (1 à 500 caractères, vide refusé).
   Enregistrer écrit aussi le placement de la personne saisi à l'étape 1, en
   remplaçant le précédent, comme « Changer de parcours » sur le plan de
   formation. Enregistrer est désactivé pendant l'envoi. Le message de succès
   ajoute le nombre de formations en brouillon. Les erreurs sont traduites, dont
   `skill_not_pickable` et `no_manager_key`.

L'étape 4 permet aussi d'ajouter, modifier et supprimer des formations (20 au
plus). Elles restent dans le constructeur, sans rien écrire, jusqu'à
l'enregistrement final, qui les envoie dans `trainingItems` ; l'API les écrit
en brouillon avec les compétences choisies, le placement et le point d'ordre
du jour, dans une seule transaction. Le formulaire est celui du plan de
formation (titre, type, compétence facultative, année, quand, coût, enveloppe
d'équipe, statut), avec deux différences : la compétence est limitée à celles
choisies à l'étape 3 (un lien vers une compétence décochée ensuite est
supprimé au retour à l'étape 4), et un coût exige une enveloppe d'équipe
choisie explicitement (pas de défaut « équipe de la personne »).

## Analyse d'écarts

`GET /api/modules/career/people/:personId/plan-builder/gap?pathId&currentLevelId&targetLevelId`

Une ligne par compétence du parcours, dans l'ordre du parcours : `selfLevel`,
`managerLevel`, `assessedOn`, `expectedLevel` au niveau cible,
`gap = expectedLevel - min(selfLevel, managerLevel)`, et `talkItThrough`
quand les niveaux auto et manager diffèrent d'au moins 1. `currentLevelId`
doit être sur le parcours et est renvoyé tel quel ; il ne change pas les
chiffres.

Une compétence sans évaluation, ou sans niveau attendu à la cible, a
`gap: null` et ne peut pas être choisie. Évaluez-la d'abord avec
`PUT people/:personId/assessments/:competencyId` (voir
[plan de formation](training-plan.fr.md)).

## Enregistrer

`POST /api/modules/career/people/:personId/plan-builder` avec `pathId`,
`currentLevelId`, `targetLevelId`, `targetDate`, `competencyIds` (0 à 4, uniques),
`trainingItems` (0 à 20, les champs d'une formation sans `draft`) et
`agendaText` (1 à 500). `targetDate` est une clé obligatoire : `YYYY-MM-DD`
ou `null` pour aucune (obligatoire pour qu'une clé omise n'efface pas une
date saisie avant). Réponse 201 : `skills`, `trainingItems`,
`oneOnOneId`, `agendaItemId`.

Tout est vérifié d'abord, puis écrit dans une seule transaction ; un refus
n'écrit rien, placement compris.

- Le placement de la personne (parcours, niveau actuel, niveau visé, date
  visée) est créé ou remplacé.
- Les compétences choisies deviennent des brouillons : niveau actuel =
  min(auto, manager), cible = niveau attendu. Une compétence déjà présente,
  même confirmée, est remplacée et redevient un brouillon.
- Les formations sont insérées en brouillon, avec les contrôles de
  `POST training-items`.
- Un point d'ordre du jour (source `plan_builder`) est ajouté à votre 1:1 en
  cours ou prochain : votre 1:1 actif le plus proche avec la personne,
  planifié à partir du début d'aujourd'hui (fuseau de la base), sinon un
  nouveau 1:1 planifié maintenant.
- Le texte est chiffré avec votre clé avant toute écriture.

L'enregistrement n'est pas idempotent : un second enregistrement met à jour
les mêmes compétences, ajoute à nouveau les formations et un second point
d'ordre du jour. L'écran doit désactiver le bouton pendant l'envoi. Deux
enregistrements concurrents sans 1:1 peuvent chacun en créer un.

## Codes d'erreur

409 : `skill_not_pickable` (hors parcours, ou sans écart positif),
`too_many_training_items`, `too_many_items` (ordre du jour du 1:1 plein),
`one_on_one_read_only` (transmis entre-temps), `no_manager_key` ; 404 :
`team_not_found`, `competency_not_found` ; 400 : `budget_team_required` ;
501 : `encryption_not_configured`.

## RGPD

Aucune nouvelle donnée : l'export et l'effacement couvrent déjà les
compétences, les formations et les points d'ordre du jour des 1:1.
