# Chiffrement par enveloppe pour les auteurs de modules

> Document provisoire — `@bosco/crypto` ne contient que la cryptographie.
> L'API stocke et utilise les clés des managers (section « Dans l'API »
> ci-dessous) ; le contrat de module qui expose chiffrement et déchiffrement
> aux modules arrive au lot 7.

bosco s'adresse aux seuls managers : les collaborateurs ne se connectent
jamais. Les données privées d'un manager (d'abord les notes d'entretien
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
  `2`), pour que les formats futurs restent lisibles :
  - clé enveloppée : `version || nonce || XChaCha20-Poly1305(clé de données ||
clé publique de recouvrement)`, liée à l'identifiant du propriétaire ;
  - clé de recouvrement : `version || crypto_box_seal(clé de données || ownerId)` ;
  - chiffré : `version || nonce || XChaCha20-Poly1305(texte clair)`.

## L'API

- `generateMasterKey()` renvoie une nouvelle clé maître de 32 octets.
- `generateManagerKey(masterKey, ownerId)` crée une paire de clés de
  recouvrement pour le manager et renvoie
  `{ wrappedKey, recoveryKey, recoveryPrivateKey }`. Stockez `wrappedKey` et
  `recoveryKey`. `recoveryPrivateKey` est remise au manager une seule fois,
  puis effacée : ne la stockez ni ne la journalisez jamais.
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
  clé d'un manager : chaque `{ ciphertext, purpose }` fourni
  est déchiffré puis rechiffré sous une nouvelle clé de données, tout ou
  rien. La nouvelle clé de données est scellée pour la clé publique liée dans
  `wrappedKey` : la clé de recouvrement du manager reste valable. Stockez la nouvelle clé enveloppée, la clé de recouvrement et tous
  les chiffrés renvoyés dans **une seule transaction**.
- `recoverManagerKey(recoveryKey, ownerId, recoveryPrivateKey, masterKey,
verify)` : voir plus bas. L'appelant efface ensuite la clé privée.
- `loadMasterKeyFromFile()` lit la clé maître dans le fichier désigné par
  `BOSCO_MASTER_KEY_FILE` ; un fichier de plus de 256 octets est refusé.
- Toute erreur lève une `CryptoError`, dont le message ne contient jamais de
  clé.

## Décisions

- **La clé maître est un fichier monté dans le conteneur**, désigné par
  `BOSCO_MASTER_KEY_FILE`. Il contient les 32 octets en base64 standard, par
  exemple la sortie de `openssl rand -base64 32`.
- **Chaque manager a sa propre clé de secours.** `generateManagerKey` crée
  une paire de clés par manager. La clé publique est stockée dans
  `wrappedKey`, sous la clé maître : qui peut écrire en base ne peut pas la
  remplacer avant une rotation. La clé privée n'est remise qu'au manager,
  une seule fois. Personne d'autre que le manager ne peut recouvrer sa clé,
  et sa clé de secours ne donne accès à ses notes à personne d'autre. Si le
  fichier de clé maître est perdu, chaque manager recouvre avec sa propre
  clé ; un manager qui a perdu la sienne perd ses notes définitivement. Qui
  détient la clé maître peut toujours tout lire via `wrappedKey`. Une boîte
  scellée ne prouve pas qui l'a scellée : `recoverManagerKey` exige donc un
  chiffré existant du propriétaire en `verify`, afin qu'une clé de
  recouvrement implantée soit refusée. Choisissez-en un écrit avant la
  falsification supposée (le plus ancien, par exemple) : qui peut écrire en
  base pourrait implanter un chiffré assorti à côté d'une clé de
  recouvrement implantée. Un propriétaire sans chiffré n'a rien à recouvrer :
  générez-lui plutôt une nouvelle clé de manager. L'API et l'application
  web remettent la clé privée au manager une seule fois, en base64 (voir
  plus bas).
- **Quand une personne change de manager, les notes d'entretien sont
  archivées, pas transférées.** Aucune fonction de transfert n'existe.

## Dans l'API

- **Stockage.** `core.manager_key` contient une ligne courante par personne
  manager (clé primaire `manager_person_id`, clé étrangère vers
  `core.person`, `ON DELETE RESTRICT`) : la `wrappedKey` et la `recoveryKey`
  (format version 2). La clé de données en clair et la clé privée de
  recouvrement ne sont jamais stockées.
- **Clé maître.** `BOSCO_MASTER_KEY_FILE` est facultative. Non définie,
  l'API démarre sans chiffrement : `POST /api/manager-key` répond 501 et le
  chiffrement ou déchiffrement en processus échoue avec une erreur claire.
  Définie vers un fichier absent ou mal formé, l'API refuse de démarrer. En
  développement local : `openssl rand -base64 32 > ~/.config/bosco/master-key`,
  hors du dépôt.
- **Routes.** `GET /api/manager-key` renvoie `{ hasKey, encryptionAvailable }`
  pour le manager connecté. `POST /api/manager-key` crée sa clé et renvoie la
  clé privée de recouvrement (base64) dans cette seule réponse, avec
  `Cache-Control: no-store` ; elle répond 409 dès qu'une clé existe, y
  compris pour les perdants de premières requêtes concurrentes. Une clé n'est
  créée que sur demande explicite du manager, jamais à la connexion ni
  paresseusement dans le chiffrement, car la clé privée doit lui parvenir
  par une réponse qu'il voit. Aucune route HTTP ne chiffre ni ne déchiffre.
- **En processus.** `ManagerKeysService` (`apps/api/src/crypto`) propose
  `encryptFor` et `decryptFor(managerPersonId, data, purpose)` : ce que le
  contrat de module exposera aux modules comme chiffrement et déchiffrement
  pour le manager courant. Un manager sans clé reçoit un 409 « no encryption
  key yet ».
- **Web.** La page d'accueil affiche aux managers connectés un panneau
  « Clé de chiffrement » : créer la clé, puis voir la clé de recouvrement une
  seule fois, avec un message « enregistrez-la maintenant ».

## Faire tourner la clé maître

Procédure d'exploitation, API arrêtée :

1. Générer le nouveau fichier de clé : `openssl rand -base64 32 > <new>`.
2. Arrêter toutes les instances de l'API.
3. Lancer `pnpm crypto:rotate-master-key --old-key-file <old> --new-key-file
<new> [--batch-size <n>]`. La commande construit l'API, puis exécute
   `node apps/api/dist/rotate-master-key.js`, et lit `DATABASE_URL` dans le
   `.env` à la racine. Codes de sortie : 0 terminé, 1 échec (relancer avec
   les mêmes fichiers pour reprendre), 2 mauvais usage. Elle n'affiche que
   des comptes, jamais de matériel de clé.
4. Faire pointer `BOSCO_MASTER_KEY_FILE` vers le nouveau fichier et
   redémarrer.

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

La rotation de la clé d'un manager (nouvelle clé de données par manager,
`rotateManagerKey`) n'est reliée à aucune commande : elle demande les
chiffrés des modules, qui viennent plus tard.

## Limites

- L'effacement mémoire est au mieux en JavaScript : les chaînes et les
  copies dans le tas WASM ne peuvent pas être effacées. Préférez un
  `Uint8Array` à une chaîne pour le texte clair.
- Un module ne lit jamais les tables d'un autre module, ni directement les
  tables de clés : l'accès passe par l'API contrat du socle (lot 7).
