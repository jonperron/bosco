# Module Tâches

Le module Tâches garde votre propre liste de tâches et votre calendrier. Seul
le manager qui a écrit une tâche la voit : la tâche d'un autre manager répond 404.

## Activation

Renseignez `BOSCO_MODULES=...,tasks` (voir [modules](modules.fr.md)). Les
routes sont sous `/api/modules/tasks/`, pour les managers connectés.

## Une tâche

- `title` (1 à 200 caractères) et `notes` (0 à 4000 caractères) ;
- `personId`, facultatif : une personne que vous gérez actuellement ;
- `dueDate`, facultative ; `startTime`, facultative (une heure demande une
  date) ; `durationMinutes`, facultative, par pas de 15 minutes (une durée
  demande une heure) ;
- `done`.

Dates et heures sont stockées telles que saisies, sans fuseau horaire. Les
tâches sont stockées en clair dans le schéma du module (non chiffrées, comme
les objectifs de carrière).

## Écrans

- Page d'accueil : une carte « Tâches du jour », avec le nombre de tâches
  faites et une case à cocher par tâche.
- « Tâches » (lien de la barre latérale, section `#tasks`) : ajout rapide
  (titre, date facultative), un calendrier de la semaine (colonnes par jour,
  lignes par heure, une ligne « toute la journée »), les listes sans date et en
  retard, et un formulaire de modification.
- Une tâche se déplace par glisser-déposer (case du calendrier, ligne « toute
  la journée », liste sans date) ou, au clavier, par le formulaire de
  modification.

## API

Sous `/api/modules/tasks` : `GET tasks?from=&to=` (tâches datées, les deux
jours inclus), `GET tasks?undated=true`, `POST tasks`, `PATCH tasks/{id}`,
`DELETE tasks/{id}`.

## Passation et RGPD

- Une tâche liée à une personne reste à son auteur. Quand l'auteur ne gère
  plus la personne, le lien affiche « ancien collaborateur » (`personName`
  vaut null).
- Export : l'export d'une personne liste les tâches du manager qui exporte
  liées à cette personne.
- Effacer une personne supprime toutes les tâches qui lui sont liées ; effacer
  un manager supprime ses tâches. Un texte libre qui nomme une personne n'est
  pas effacé.
- Purge : les tâches faites plus anciennes que la rétention du module, réglée
  par `MODULE_RETENTION_DAYS=tasks:<jours>` (désactivée par défaut).

Hors v1 : récurrence, projets ou étiquettes, notifications, Google Calendar,
partage. Le module ne lance aucun job.
