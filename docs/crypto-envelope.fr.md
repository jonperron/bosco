# Chiffrement par enveloppe pour les auteurs de modules

> Document provisoire — `@bosco/crypto` ne contient que la cryptographie.
> L'API stocke et utilise les clés des managers (section « Dans l'API »
> ci-dessous) ; le contrat de module qui expose chiffrement et déchiffrement
> aux modules arrive au lot 7.

bosco s'adresse aux seuls managers : les collaborateurs ne se connectent
jamais et n'ont pas de compte (un module peut leur servir un formulaire
public à jeton, voir `modules.fr.md`). Les données privées d'un manager (d'abord les notes d'entretien
individuel) sont chiffrées avec une clé qui lui est propre. Ce guide décrit
le schéma et l'API qu'un module utilise.

## Le schéma

- La **clé maître de l'installation** (KEK, 32 octets) chiffre une **clé de
  données par manager**. La clé maître ne chiffre jamais les données
  elles-mêmes.
- Les données sont scellées avec **XChaCha20-Poly1305**, sous un nonce
  aléatoire de 24 octets.
- Les données associées lient l'**identifiant du propriétaire** et
  l'**usage** (`purpose`). Mettez l'identifiant de l'enregistrement dans
  l'usage, par exemple `one-on-one-note:<id>` : un chiffré déplacé vers une
  autre ligne, ou vers un autre manager, ne se déchiffre plus.
- Chaque valeur stockée commence par un **octet de version** (actuellement
  `3`), pour que les formats futurs restent lisibles. Aucun lecteur n'existe
  pour les versions précédentes :
  - clé enveloppée : `version || nonce || XChaCha20-Poly1305(clé de
données)`, avec l'identifiant du propriétaire et la version comme
    données associées ;
  - chiffré : `version || nonce || XChaCha20-Poly1305(texte clair)`.

## L'API

- `generateMasterKey()` renvoie une nouvelle clé maître de 32 octets.
- `generateManagerKey(masterKey, ownerId)` crée la clé de données du manager
  et renvoie la `wrappedKey` à stocker.
- `encrypt(plaintext, wrappedKey, masterKey, { ownerId, purpose })` et
  `decrypt(ciphertext, wrappedKey, masterKey, { ownerId, purpose })`. Le
  texte clair renvoyé par `decrypt` appartient à l'appelant : effacez-le avec
  `fill(0)` après usage.
- `rewrapManagerKey(wrappedKey, ownerId, oldMasterKey, newMasterKey)` fait
  tourner la clé maître : la clé de données est ré-enveloppée, les données
  ne bougent pas. Une clé déjà enveloppée sous la nouvelle clé maître est
  renvoyée telle quelle : une rotation interrompue se reprend en la
  relançant sur tous les managers. Gardez l'ancien fichier de clé maître
  jusqu'à ce que cette passe ait réussi.
- `rotateManagerKey(wrappedKey, masterKey, ownerId, items)` fait tourner la
  clé d'un manager : chaque `{ ciphertext, purpose }` fourni est déchiffré
  puis rechiffré sous une nouvelle clé de données, tout ou rien. Stockez la
  nouvelle clé enveloppée et tous les chiffrés renvoyés dans **une seule
  transaction**.
- `loadMasterKeyFromFile()` lit la clé maître dans le fichier désigné par
  `BOSCO_MASTER_KEY_FILE` ; un fichier de plus de 256 octets est refusé.
- Toute erreur lève une `CryptoError`, dont le message ne contient jamais de
  clé. `decrypt` lève `CiphertextNotOpenedError` quand le chiffré ne s'ouvre
  pas (mauvaise clé ou finalité, altéré, tronqué), et `UnsupportedFormatError`
  quand son octet de format initial manque ou désigne un format que cette
  version de Bosco ne lit pas. Les données peuvent être intactes : n'abandonnez jamais
  un champ sur `UnsupportedFormatError`. Après un retour arrière à travers un
  changement de format, les effacements et exports qui touchent des données
  au format plus récent échouent jusqu'au redéploiement de la version plus
  récente.

## Décisions

- **La clé maître est un fichier monté dans le conteneur**, désigné par
  `BOSCO_MASTER_KEY_FILE`. Il contient les 32 octets en base64 standard, par
  exemple la sortie de `openssl rand -base64 32`.
- **Il n'y a pas de clé de secours.** Chaque manager a une clé de données,
  enveloppée par la clé maître. Supprimer cette clé enveloppée efface les
  données chiffrées du manager (suppression RGPD). Auparavant, le socle
  rechiffre les notes 1:1 que le manager a écrites pour le manager actuel de
  la personne concernée : elles sont conservées, pas perdues. La conséquence est
  claire : **qui détient le fichier de clé maître peut lire les notes de tous
  les managers, et perdre le fichier fait perdre toutes les notes.** Le seul
  recours est une sauvegarde du fichier de clé maître, conservée à part des
  sauvegardes de la base (voir « Sauvegarder la clé maître »).
- **Quand une personne change de manager, les notes d'entretien sont
  archivées, pas transférées.** Aucune fonction de transfert n'existe.

## Dans l'API

- **Stockage.** `core.manager_key` contient une ligne courante par personne
  manager (clé primaire `manager_person_id`, clé étrangère vers
  `core.person`, `ON DELETE RESTRICT`) : la `wrappedKey` (format version 3). La clé de données en clair n'est
  jamais stockée.
- **Clé maître.** `BOSCO_MASTER_KEY_FILE` est facultative. Non définie,
  l'API démarre sans chiffrement : `POST /api/manager-key` répond 501 et le
  chiffrement ou déchiffrement en processus échoue avec une erreur claire.
  Définie vers un fichier absent ou mal formé, l'API refuse de démarrer. En
  développement local : `openssl rand -base64 32 > ~/.config/bosco/master-key`,
  hors du dépôt.
- **Routes.** `GET /api/manager-key` renvoie `{ hasKey, encryptionAvailable }`
  pour le manager connecté. `POST /api/manager-key` crée sa clé et répond 204
  sans corps ; elle répond 409 dès qu'une clé existe, y compris pour les
  perdants de premières requêtes concurrentes. Une clé n'est créée que sur
  demande explicite du manager, jamais à la connexion ni paresseusement dans
  le chiffrement. Aucune route HTTP ne chiffre ni ne déchiffre.
- **En processus.** `ManagerKeysService` (`apps/api/src/crypto`) propose
  `encryptFor` et `decryptFor(managerPersonId, data, purpose)` : ce que le
  contrat de module exposera aux modules comme chiffrement et déchiffrement
  pour le manager courant. Un manager sans clé reçoit un 409 « no encryption
  key yet ».
- **Web.** La page Paramètres (`#settings`) affiche aux managers connectés un panneau
  « Clé de chiffrement » : créer la clé.

## Sauvegarder la clé maître

Copiez le fichier désigné par `BOSCO_MASTER_KEY_FILE` à un endroit sûr qui
n'est pas la sauvegarde de la base : un gestionnaire de mots de passe ou une
copie hors ligne scellée, lisible par le moins de personnes possible. Une
sauvegarde de la base seule ne se lit pas sans lui, et la clé seule ne lit
rien sans la base : les garder séparés préserve cela. Sauvegardez-la à
nouveau après chaque rotation de la clé maître. Si le fichier est perdu sans
sauvegarde, toutes les notes chiffrées sont perdues définitivement. Pour les
exports de la base, voir le [guide de sauvegarde et restauration](backup.fr.md).

## Faire tourner la clé maître

Procédure d'exploitation, API arrêtée :

1. Générer le nouveau fichier de clé : `openssl rand -base64 32 > <new>`.
2. Arrêter toutes les instances de l'API.
3. Installation Docker : lancer la commande dans l'image, avec la nouvelle
   clé montée à côté de l'ancienne (`bosco-local` avec `--profile local` en
   mode local) :

   ```sh
   docker compose run --rm --no-deps \
     -v /path/to/new-master-key:/run/secrets/bosco-master-key.new:ro \
     bosco rotate-master-key --old-key-file /run/secrets/bosco-master-key \
     --new-key-file /run/secrets/bosco-master-key.new
   ```

   Checkout des sources : lancer `pnpm crypto:rotate-master-key
--old-key-file <old> --new-key-file <new> [--batch-size <n>]`. Elle lit
   `DATABASE_URL` dans le `.env` à la racine. Codes de sortie : 0 terminé, 1
   échec (relancer avec les mêmes fichiers pour reprendre), 2 mauvais usage.
   Les deux formes n'affichent que des comptes, jamais de matériel de clé.

4. Installation Docker : faire pointer `BOSCO_MASTER_KEY_PATH` (dans `.env`)
   vers le nouveau fichier et lancer `docker compose up -d --wait`. Checkout
   des sources : faire pointer `BOSCO_MASTER_KEY_FILE` vers le nouveau fichier
   et redémarrer.

Défaut recommandé : conserver l'ancien fichier de clé jusqu'à la réussite
de l'exécution, et tant que vous gardez des sauvegardes de la base
antérieures à la rotation : elles ne s'ouvrent qu'avec l'ancienne clé.

Ce que fait l'exécution :

- Elle vérifie d'abord qu'une clé stockée s'ouvre avec l'ancienne clé (ou
  avec la nouvelle, en cas de reprise).
- Elle bascule l'empreinte stockée (`core.master_key_state`) vers la
  nouvelle clé et lève le drapeau `rotating`.
- Elle ré-enveloppe les clés par lots, une transaction par lot, avec un
  compare-and-swap par ligne ; les clés déjà ré-enveloppées sont ignorées.
- Elle baisse le drapeau.

Tant que le drapeau est levé (exécution en cours ou interrompue), la
création de clé répond 503 `master_key_busy`. Une API encore lancée avec
l'ancienne clé répond 503 `master_key_mismatch` à la création de clé, et
son chiffrement et déchiffrement échouent une fois les clés
ré-enveloppées : d'où l'arrêt préalable de toutes les instances. Au démarrage, après les
migrations, l'API compare l'empreinte de sa clé à `core.master_key_state` et
refuse de démarrer en cas de différence (« The master key file does not
match the database ... »). Sans état stocké, toute clé est acceptée. Le 503
relatif à une clé tournée est journalisé en erreur une fois par processus,
puis en avertissement. Lancer la
commande avec l'ancien et le nouveau fichier échangés annule la rotation.
Les attentes de verrou sont bornées à 5 s et les requêtes à 30 s. Aucune
nouvelle variable `.env`, aucune route HTTP (pas d'administrateur en v0).

Si une relance échoue toujours sur la même ligne avec `cannot rewrap the key
of manager <uuid>: it opens under neither key file`, cette clé stockée est
abîmée ou a été écrite sous une troisième clé. Toutes les instances restant
arrêtées :

1. Le `<uuid>` est l'identifiant de personne du manager
   (`core.manager_key.manager_person_id`).
2. Soit restaurer le `wrapped_key` de cette ligne depuis une sauvegarde de
   la base prise après la création de la clé du manager et avant l'incident
   (une sauvegarde plus ancienne peut contenir une autre clé de données, et
   la relance échoue de nouveau sur une ligne qui ne s'ouvre avec aucun des
   deux fichiers), soit, si le manager accepte de perdre les données
   privées chiffrées pour lui, supprimer cette seule clé (`DELETE FROM
core.manager_key WHERE manager_person_id = '<uuid>'`) : ses
   données chiffrées existantes ne s'ouvrent plus, et il crée une nouvelle clé à la
   prochaine utilisation.
3. Relancer la commande avec les mêmes fichiers : elle termine et remet le
   drapeau `rotating` à faux. Ne pas modifier le drapeau à la main : une
   clé encore sous l'ancienne clé maître ferait échouer tout chiffrement et
   tout déchiffrement.

La rotation de la clé d'un manager (nouvelle clé de données par manager,
`rotateManagerKey`) n'est reliée à aucune commande : elle demande les
chiffrés des modules, qui viennent plus tard.

## Limites

- L'effacement mémoire est au mieux en JavaScript : les chaînes et les
  copies dans le tas WASM ne peuvent pas être effacées. Préférez un
  `Uint8Array` à une chaîne pour le texte clair.
- Un module ne lit jamais les tables d'un autre module, ni directement les
  tables de clés : l'accès passe par l'API contrat du socle (lot 7).
