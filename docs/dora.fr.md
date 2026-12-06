# Module DORA

Le module DORA affiche les quatre métriques de livraison DORA de chaque équipe
dont vous êtes responsable, alimentées par votre CI : fréquence de déploiement,
délai de livraison, taux d'échec des changements et temps de rétablissement,
plus le taux de reprise. Les chiffres sont par équipe ; rien ne nomme une personne.

## Activation

Renseignez `BOSCO_MODULES=...,dora` (voir [modules](modules.fr.md)). Le module
détient les droits `people:read` et `ingest`. Le module ajoute une entrée
« DORA » à la barre latérale (`#dora`).

## La page

Choisissez une équipe et une période (dates Du et Au, par défaut les 28
derniers jours, en UTC). La page affiche les cinq chiffres : fréquence de
déploiement par semaine, délai de livraison, taux d'échec des changements,
taux de reprise et délai de restauration. Chacun s'accompagne de son nombre
de lignes ; sans ligne, il indique « Aucune donnée », jamais 0. Les durées
sont en minutes, heures ou jours.

Cliquez sur un chiffre pour voir d'où il vient : les déploiements (date,
service, résultat, reprise, SHA des commits avec « et N autres », lien vers
l'exécution de CI) ou, pour le délai de restauration, les incidents (début,
service, résolu le, restauré en, lien). Seuls les liens https sont cliquables ; ils
s'ouvrent dans un nouvel onglet.

Le panneau des jetons crée un jeton à partir d’un libellé. Le jeton s'affiche
une seule fois, avec des boutons pour copier le jeton, une commande curl prête
à l'emploi (l'adresse de cette installation et le jeton) et l'étape GitHub
Actions (secrets `DORA_TOKEN` et `BOSCO_URL`). La liste montre le libellé, la
date de création et le dernier usage (« Jamais » sinon). La révocation demande
d'abord une confirmation en ligne.

## Jetons

Un job de CI pousse avec un jeton lié à une équipe. Sous `/api/modules/dora`,
pour les managers connectés :

- `POST tokens` `{teamId, label}` (label de 1 à 100 caractères) : 201 avec le
  `token`, affiché une seule fois (`Cache-Control: no-store`) ; seul son SHA-256
  est conservé.
- `GET tokens?team=` : `[{id, teamId, label, createdAt, lastUsedAt}]`.
- `DELETE tokens/{id}` : 204. La ligne est supprimée et le jeton répond 401
  aussitôt.

Une équipe dont un autre manager est responsable répond 404.

## Pousser depuis la CI

Sous `/api/ingest/modules/dora`, avec `Authorization: Bearer <token>`. Un jeton
absent, inconnu ou révoqué reçoit le même 401. Déploiements de production
uniquement. Les deux routes répondent 204.

- `POST deployments` : `externalId` (1 à 200), `service` (1 à 100), `deployedAt`
  (RFC 3339), `outcome` (`success` ou `failure`), `rework` (booléen), `url`
  optionnelle (https avec un hôte de lettres, chiffres, points et tirets, port optionnel de 1 à 5 chiffres, sans identifiants, 2000 caractères ASCII
  imprimables au plus), `changes` optionnel (0 à 1000 `{sha, committedAt}` :
  `sha` de 7 à 64 caractères hexadécimaux, `committedAt` pas après `deployedAt`).
- `POST incidents` : `externalId`, `service`, `startedAt`, `resolvedAt`
  optionnel (pas avant `startedAt`), `url` optionnelle.

Un envoi fait un upsert sur (équipe, `externalId`) : il remplace la ligne, changes
compris. Les champs texte refusent les caractères de contrôle et de format.
Aucun champ ne peut nommer une personne : les champs inconnus sont refusés (un
`author` ou un `title` donne 400 et rien n'est stocké). Le corps est limité à
100 Kio, et les écritures sont limitées par IP (429 avec `Retry-After`).

```sh
curl -X POST "$BOSCO_URL/api/ingest/modules/dora/deployments" \
  -H "Authorization: Bearer $DORA_TOKEN" -H "Content-Type: application/json" \
  -d '{"externalId":"run-42","service":"web","deployedAt":"2026-12-06T10:00:00Z",
       "outcome":"success","rework":false,
       "changes":[{"sha":"3f2a9c1","committedAt":"2026-12-06T08:30:00Z"}]}'
```

Étape GitHub Actions (secrets `DORA_TOKEN` et `BOSCO_URL`) :

```yaml
- name: Report deployment to Bosco
  run: |
    curl --fail -X POST "$BOSCO_URL/api/ingest/modules/dora/deployments" \
      -H "Authorization: Bearer $DORA_TOKEN" -H "Content-Type: application/json" \
      -d "{\"externalId\":\"${{ github.run_id }}-${{ github.run_attempt }}\",\"service\":\"web\",
           \"deployedAt\":\"$(date -u +%Y-%m-%dT%H:%M:%SZ)\",
           \"outcome\":\"success\",\"rework\":false,
           \"url\":\"${{ github.server_url }}/${{ github.repository }}/actions/runs/${{ github.run_id }}\",
           \"changes\":[{\"sha\":\"${{ github.sha }}\",\"committedAt\":\"$(git log -1 --format=%cI)\"}]}"
  env:
    BOSCO_URL: ${{ secrets.BOSCO_URL }}
    DORA_TOKEN: ${{ secrets.DORA_TOKEN }}
```

## Lire les métriques

Sous `/api/modules/dora`, pour le responsable de l'équipe (`team=`). `from` et
`to` sont des dates `YYYY-MM-DD` en UTC, bornes incluses ; par défaut les 28
derniers jours jusqu'à aujourd'hui, 366 jours au plus.

- `GET overview?team&from&to` : `deploymentFrequency` (par semaine), `leadTime`
  (médiane en secondes du commit au déploiement, sur les changes),
  `changeFailureRate`, `reworkRate` (0 à 1, sur les déploiements) et
  `timeToRestore` (médiane en secondes sur les incidents résolus dans la
  période). Chacun vaut `{value, rows}` ; `value` est null quand `rows` vaut 0.
  Les médianes utilisent `percentile_cont` de Postgres.
- `GET deployments?team&from&to` : du plus récent au plus ancien, 500 au plus
  (`truncated` signale qu'il y en a d'autres), chacun avec ses 100 premiers
  changes et `changeCount`.
- `GET incidents?team&from&to` : `resolved`, exactement les incidents sur
  lesquels repose `timeToRestore` (résolus dans la période, du plus récemment
  résolu au plus ancien : sa longueur est le `rows` de la métrique), et `open`,
  les incidents commencés avant la fin de la période et non résolus à cette
  date (du plus récent au plus ancien), que la métrique ne compte pas. Chaque
  liste en contient 500 au plus, avec `resolvedTruncated` et `openTruncated`.

## RGPD

L'export d'un manager ajoute l'équipe, le label et les dates de ses jetons (jamais
le jeton). L'effacement d'un manager supprime tous les jetons, déploiements,
changes et incidents de ses équipes. Pas de purge de rétention en v1.

## Hors v1

Récupération depuis GitHub ou GitLab, paliers de performance, détail par
service, graphiques, alertes, purge de rétention, environnements autres que la
production.
