# Module Budget

Le module Budget garde le budget annuel de chaque équipe que vous possédez :
ce qui a été alloué, et ce qui est prévu ou dépensé, sur trois lignes
(effectifs, licences, dépenses). Seul le propriétaire d'une équipe voit son
budget.

## Activation

Renseignez `BOSCO_MODULES=...,budget` (voir [modules](modules.fr.md)). Les
routes sont sous `/api/modules/budget/`, pour les managers connectés.

## Ce qu'il contient

Une allocation par équipe, année et ligne (`headcount`, `licences`,
`expenses`), et trois sortes de lignes :

- Postes ouverts : `title` (1 à 200 caractères), mois de début, un coût annuel
  estimé du poste (jamais le salaire d'une personne), un état (ouvert,
  pourvu, annulé).
- Licences : `name` (1 à 200), `vendor` (0 à 200), `seats` (1 à 100000), coût
  unitaire, facturation `monthly` ou `yearly`, date de renouvellement
  facultative. Coût annuel = places x coût unitaire x 12 (mensuel) ou x 1
  (annuel).
- Dépenses : date, `label` (1 à 200), montant, et une `category` libre (0 à 60
  caractères).

Les montants sont des centimes entiers dans la devise de l'installation, de 0 à
moins de 10^12. Les années vont de 2000 à 2100. Les lignes sont stockées en
clair dans le schéma du module.

## Droits

Seul le propriétaire d'une équipe lit ou écrit son budget. Une équipe d'un
autre manager, ou une de ses lignes, répond 404 (`team_not_found`, ou
`position_not_found`, `licence_not_found`, `expense_not_found`).

## API

Sous `/api/modules/budget` :

- `GET overview?team=&year=` ;
- `PUT allocations` ;
- `GET`, `POST`, `PATCH {id}`, `DELETE {id}` sur `positions`, `licences` et
  `expenses` (les listes prennent `team` et `year`). `PATCH` accepte
  n'importe quel sous-ensemble de champs ; `teamId` est refusé.
- `GET licences?renewingFrom=&renewingTo=` : les licences qui se renouvellent
  dans cette fenêtre, sur toutes vos équipes, pour la page d'accueil. Les deux
  jours sont inclus ; la fenêtre fait 366 jours au plus.

## Règles de la vue d'ensemble

Par équipe et année, pour chaque ligne : alloué (0 si non défini), utilisé, et
reste = alloué - utilisé (il peut être négatif).

- Effectifs utilisés : le coût annuel des postes ouverts et pourvus qui
  commencent dans l'année. C'est une estimation, sans prorata par mois.
- Licences utilisées : le coût annuel des licences de l'année.
- Dépenses utilisées : la somme des dépenses de l'année.
- `expenseCategories` : les catégories déjà utilisées par l'équipe, pour en
  suggérer une.

## Formation

La formation reste dans [career](career.fr.md), avec son propre budget. La page
Budget y renvoie par un lien et n'affiche aucun montant de formation.

## Passation et RGPD

- Quand un manager exporte ses propres données, l'export contient une section
  `modules.budget` avec les lignes qu'il a écrites : `allocations`
  (`teamId`, `year`, `line`, `allocatedCents`), `positions`, `licences` et
  `expenses`, dans la forme des routes de liste. L'export de toute autre
  personne (un report, un autre manager) n'a pas de section budget.
- Effacer un manager supprime les lignes qu'il a écrites. Un texte libre qui
  nomme quelqu'un n'est pas effacé.
- Une équipe ne change jamais de propriétaire dans le cœur : rien à passer.
- Pas de purge, pas de jobs.

## Page

Ouvrir `#budget` (entrée « Budget » de la barre latérale, seulement quand le
module `budget` est activé ; sinon l'adresse retombe sur la vue du jour).
Choisir une équipe (les vôtres ; sans équipe, un lien vers la page Équipes) et
une année (de 2000 à 2100, l'année en cours par défaut).

- Vue d'ensemble : une ligne pour les postes, les licences et les dépenses,
  avec le montant alloué (à saisir puis Enregistrer), le prévu ou dépensé (un
  bouton qui ouvre dessous les lignes qu'il additionne) et le reste, qui peut
  être négatif. Une ligne Total la clôt ; la ligne des effectifs montre aussi
  le nombre de membres de l'équipe et les postes ouverts.
- Formation : aucun montant ici. Avec le module career, un lien mène à la page
  Équipes, où le budget formation de chaque équipe est tenu ; sinon, la ligne
  indique que career est désactivé.
- Lignes, une section à la fois, avec liste, ajout, modification et
  suppression : postes ouverts (intitulé, mois de début, coût annuel estimé,
  état), licences (nom, éditeur, sièges, coût unitaire, facturation mensuelle
  ou annuelle, date de renouvellement facultative) et dépenses (date,
  libellé, catégorie, montant ; les catégories proposent celles déjà utilisées
  par l'équipe). Les montants se saisissent dans la devise de l'installation.
- Accueil : une carte « Licences à renouveler » liste les licences de toutes
  vos équipes qui se renouvellent sous 30 jours, chacune renvoyant vers la page.
