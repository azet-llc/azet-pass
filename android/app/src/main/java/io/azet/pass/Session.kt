package io.azet.pass

import android.content.Context
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.bitwarden.core.ClientManagedTokens
import com.bitwarden.core.ClientSettings
import com.bitwarden.core.DeviceType
import com.bitwarden.core.InitOrgCryptoRequest
import com.bitwarden.core.InitUserCryptoMethod
import com.bitwarden.core.InitUserCryptoRequest
import com.bitwarden.core.MasterPasswordUnlockData
import com.bitwarden.core.WrappedAccountCryptographicState
import com.bitwarden.crypto.HashPurpose
import com.bitwarden.fido.CheckUserOptions
import com.bitwarden.fido.ClientData
import com.bitwarden.fido.Fido2CredentialAutofillView
import com.bitwarden.fido.Origin
import com.bitwarden.fido.PublicKeyCredentialAuthenticatorAssertionResponse
import com.bitwarden.fido.PublicKeyCredentialAuthenticatorAttestationResponse
import com.bitwarden.crypto.Kdf
import com.bitwarden.generators.PassphraseGeneratorRequest
import com.bitwarden.generators.PasswordGeneratorRequest
import com.bitwarden.sdk.Client
import com.bitwarden.sdk.CheckUserAndPickCredentialForCreationResult
import com.bitwarden.sdk.CheckUserResult
import com.bitwarden.sdk.CipherViewWrapper
import com.bitwarden.sdk.Fido2CredentialStore
import com.bitwarden.sdk.Fido2UserInterface
import com.bitwarden.sdk.UiHint
import com.bitwarden.sdk.azetCipherRequestJson
import com.bitwarden.sdk.azetCiphersFromJson
import com.bitwarden.sdk.azetCollectionsFromJson
import com.bitwarden.sdk.azetFamilyEncrypt
import com.bitwarden.sdk.azetFamilyMake
import com.bitwarden.sdk.azetFamilyUnwrap
import com.bitwarden.sdk.azetFamilyWrap
import com.bitwarden.collections.CollectionView
import com.bitwarden.core.FingerprintRequest
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonArray
import kotlinx.serialization.json.putJsonObject
import com.bitwarden.sdk.azetSendFromJson
import com.bitwarden.send.AuthType
import com.bitwarden.send.SendTextView
import com.bitwarden.send.SendType
import com.bitwarden.send.SendView
import com.bitwarden.vault.Cipher
import com.bitwarden.vault.CipherListView
import com.bitwarden.vault.CipherListViewType
import com.bitwarden.vault.CipherRepromptType
import com.bitwarden.vault.CipherType
import com.bitwarden.vault.CipherView
import com.bitwarden.vault.EncryptionContext
import com.bitwarden.vault.Fido2CredentialNewView
import com.bitwarden.vault.LoginUriView
import com.bitwarden.vault.LoginView
import com.bitwarden.vault.TotpResponse
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import java.time.Instant

enum class Phase { SignedOut, Locked, Unlocked }

/** One per app process: the AZET Pass account on this phone. The autofill service reads the same object. */
object Session {
    lateinit var store: Store
    private lateinit var api: Api
    private var client: Client? = null
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    private var lockJob: Job? = null

    var phase by mutableStateOf(Phase.SignedOut); private set
    var items by mutableStateOf<List<CipherListView>>(emptyList()); private set
    var lastSync by mutableStateOf<Instant?>(null); private set
    var syncError by mutableStateOf<String?>(null); private set
    private var ciphers: Map<String, Cipher> = emptyMap()
    var families by mutableStateOf<List<Family>>(emptyList()); private set
    /** Shared vaults (collections) this account can see, names decrypted. */
    var vaults by mutableStateOf<List<CollectionView>>(emptyList()); private set
    private var orgKeys: Map<String, String> = emptyMap()
    private var publicKey: String? = null
    /** Kept in memory while unlocked by typing: joining a family with recovery on needs a proof of it. */
    private var lastPassword: String? = null
    val typedPassword get() = lastPassword != null
    /** An invite link the app was opened with; it waits through sign-up, sign-in and unlock. */
    var pendingInvite by mutableStateOf<Invite?>(null)
    /** True when this account was just made from the pending invite (it was told an organizer can help it back in). */
    var madeFromInvite = false
    /** The sign-up mail link the app was opened with. */
    var pendingSignup by mutableStateOf<SignupProof?>(null)
    var parentMode by mutableStateOf(false)

    fun init(ctx: Context) {
        if (::store.isInitialized) return
        store = Store(ctx.applicationContext)
        api = Api(store.deviceId)
        api.onTokens = { a, r -> store.account = store.account?.copy(access = a, refresh = r ?: store.account?.refresh) }
        store.account?.let { api.access = it.access; api.refresh = it.refresh; phase = Phase.Locked }
        parentMode = store.parentMode
        accountName = store.account?.name
    }

    val email get() = store.account?.email
    /** The name on the blue card: the account name, else the part of the email before @. */
    /** Held as screen state: the name arrives with the first sync, after the home screen is already drawn. */
    var accountName by mutableStateOf<String?>(null)
    val displayName get() = accountName?.takeIf { it.isNotBlank() } ?: email?.substringBefore("@").orEmpty()
    private fun kdf(a: Account) = Kdf.Pbkdf2(a.kdfIterations.toUInt())

    private fun newClient() = Client(object : ClientManagedTokens { override suspend fun getAccessToken() = api.access },
        ClientSettings("$SERVER/identity", "$SERVER/api", "AZET Pass Android", DeviceType.ANDROID, store.deviceId, CLIENT_VERSION, null))

    private fun c() = client ?: error("locked")

    suspend fun signIn(rawEmail: String, password: String, code: String?) {
        val email = rawEmail.trim().lowercase()
        val pre = api.prelogin(email)
        if ((pre["kdf"] ?: pre["Kdf"])?.jsonPrimitive?.intOrNull ?: 0 != 0) throw ApiError(0, "This account uses Argon2id. Switch it to PBKDF2 in the web vault, then sign in here.")
        val iterations = (pre["kdfIterations"] ?: pre["KdfIterations"])?.jsonPrimitive?.intOrNull ?: 600_000
        val hash = newClient().auth().hashPassword(email, password, Kdf.Pbkdf2(iterations.toUInt()), HashPurpose.SERVER_AUTHORIZATION)
        val t = api.token(email, hash, code)
        val s = { k: String -> (t[k] ?: t[k.replaceFirstChar { it.lowercase() }])?.jsonPrimitive?.contentOrNull ?: "" }
        store.account = Account(userId = jwtSubject(api.access) ?: "", email = email, kdfIterations = iterations, key = s("Key"), privateKey = s("PrivateKey"),
            access = api.access, refresh = api.refresh, deviceId = store.deviceId)
        unlock(password)
    }

    private suspend fun initCrypto(method: InitUserCryptoMethod) {
        val a = store.account ?: error("signed out")
        client?.close()
        client = newClient().also {
            it.crypto().initializeUserCrypto(InitUserCryptoRequest(a.userId, kdf(a), a.email, WrappedAccountCryptographicState.V1(a.privateKey), method, null))
        }
    }

    suspend fun unlock(password: String) {
        val a = store.account ?: return
        try { initCrypto(InitUserCryptoMethod.MasterPasswordUnlock(password, MasterPasswordUnlockData(kdf(a), a.key, a.email))) }
        catch (e: Exception) { client = null; throw ApiError(0, "That account password is not right.") }
        lastPassword = password
        afterUnlock()
    }

    suspend fun unlockWithKey(userKey: String) { initCrypto(InitUserCryptoMethod.DecryptedKey(userKey)); afterUnlock() }
    suspend fun userKey(): String = c().crypto().getUserEncryptionKey()
    /** True when this is the account password (for items that ask for it again). */
    suspend fun verifyPassword(password: String): Boolean {
        val a = store.account ?: return false
        return runCatching { c().auth().validatePasswordUserKey(password, a.key) }.isSuccess
    }

    private suspend fun afterUnlock() {
        store.syncJson?.let { runCatching { apply(it) } }
        phase = Phase.Unlocked
        touch()
        // The caller's screen leaves the composition when the phase changes, so the fresh sync runs in our own scope.
        scope.launch { runCatching { sync() }.onFailure { android.util.Log.w("AzetPass", "sync", it); syncError = it.message ?: it.javaClass.simpleName } }
    }

    /** Re-arms auto-lock; every screen calls it on interaction. */
    fun touch() {
        lockJob?.cancel()
        val m = store.lockMinutes
        if (m > 0 && phase == Phase.Unlocked) lockJob = scope.launch { delay(m * 60_000L); lock() }
        touchedAt = android.os.SystemClock.elapsedRealtime()
    }

    private var touchedAt = 0L
    /** The timer above stands still while the phone sleeps, so whoever is about to hand out a secret asks this first. */
    fun lockIfIdle() {
        val m = store.lockMinutes
        if (m > 0 && phase == Phase.Unlocked && android.os.SystemClock.elapsedRealtime() - touchedAt > m * 60_000L) lock()
    }

    /** Set by "Lock now": the lock screen then waits for a tap instead of asking for a fingerprint straight away. Cleared when the app leaves the screen. */
    var lockedByHand = false
    /** An otpauth:// link the app was opened with, waiting for the new-item screen. */
    var pendingOtp: String? = null

    fun lock() {
        lockJob?.cancel(); client?.close(); client = null; items = emptyList(); ciphers = emptyMap()
        families = emptyList(); vaults = emptyList(); orgKeys = emptyMap(); lastPassword = null
        if (store.account != null) phase = Phase.Locked
    }
    fun signOut() { lock(); store.signOut(); publicKey = null; madeFromInvite = false; accountName = null; parentMode = false; store.parentMode = false /* the next person to sign in gets the full app */; phase = Phase.SignedOut }

    suspend fun sync() {
        val text = api.raw("GET", "/api/sync?excludeDomains=true")
        store.syncJson = text
        apply(text)
        lastSync = Instant.now(); syncError = null
    }

    private suspend fun apply(text: String) {
        val obj = json.parseToJsonElement(text).jsonObject
        val profile = obj["profile"]?.jsonObject
        // a new object: the same one changed in place is "equal" to itself, so the screens showing the name never update
        store.account?.let { a ->
            store.account = a.copy(key = profile?.get("key")?.jsonPrimitive?.contentOrNull ?: a.key,
                privateKey = profile?.get("privateKey")?.jsonPrimitive?.contentOrNull ?: a.privateKey,
                name = profile?.get("name")?.jsonPrimitive?.contentOrNull)
            accountName = store.account?.name
        }
        publicKey = profile?.get("accountKeys").obj()?.get("publicKeyEncryptionKeyPair").obj()?.str("publicKey") ?: publicKey
        families = (profile?.get("organizations") as? JsonArray).orEmpty().mapNotNull { it.obj() }.map { m ->
            Family(m.str("id").orEmpty(), m.str("name").orEmpty(), m.int("azetRole") ?: m.int("type") ?: 2, m.int("status") ?: 0,
                m.str("organizationUserId").orEmpty(), m.str("key"), m["resetPasswordEnrolled"]?.let { runCatching { it.jsonPrimitive.booleanOrNull }.getOrNull() } ?: false)
        }
        // The family key arrives only after the organizer lets this account in.
        val open = families.filter { it.status == 2 && it.key != null }
        if (open.isNotEmpty()) {
            runCatching { c().crypto().initializeOrgCrypto(InitOrgCryptoRequest(open.associate { it.id to it.key!! })) }
            val uk = c().crypto().getUserEncryptionKey(); val pk = store.account?.privateKey.orEmpty()
            orgKeys = open.mapNotNull { f -> runCatching { f.id to azetFamilyUnwrap(uk, pk, f.key!!) }.getOrNull() }.toMap()
        } else orgKeys = emptyMap()
        vaults = runCatching { c().vault().collections().decryptList(azetCollectionsFromJson(text)) }.getOrDefault(emptyList())
        val list = azetCiphersFromJson(text)
        ciphers = list.mapNotNull { x -> x.id?.let { it to x } }.toMap()
        items = c().vault().ciphers().decryptList(list.filter { it.deletedDate == null })
    }

    suspend fun view(id: String): CipherView = c().vault().ciphers().decrypt(ciphers[id] ?: error("missing"))

    /** Creates or updates an item; returns its id. A new item with a family and shared vaults set goes into those
     *  vaults (the SDK encrypts it with the family key). */
    suspend fun save(view: CipherView): String {
        val ctx = c().vault().ciphers().encrypt(view)
        val body = azetCipherRequestJson(ctx)
        val r = when {
            view.id != null -> api.obj("PUT", "/api/ciphers/${view.id}", body)
            view.organizationId != null -> api.obj("POST", "/api/ciphers/create",
                """{"cipher":$body,"collectionIds":${buildJsonArray { view.collectionIds.forEach { add(kotlinx.serialization.json.JsonPrimitive(it)) } }}}""")
            else -> api.obj("POST", "/api/ciphers", body)
        }
        sync(); return r["id"]?.jsonPrimitive?.contentOrNull ?: view.id ?: ""
    }

    // Sign-up

    /** Asks the server to mail the sign-up link to this address. */
    suspend fun requestSignupMail(email: String) {
        api.raw("POST", "/identity/accounts/register/send-verification-email",
            buildJsonObject { put("email", email.trim().lowercase()); put("name", null as String?); put("receiveMarketingEmails", false) }.toString(), auth = false)
    }

    /** A new account. Proof of the address is the mailed link's token, or a family invite for that exact address. */
    suspend fun signUp(rawEmail: String, name: String, password: String, mailToken: String?, invite: Invite?) {
        val email = rawEmail.trim().lowercase()
        val k = newClient().auth().makeRegisterKeys(email, password, Kdf.Pbkdf2(600_000u))
        api.raw("POST", "/identity/accounts/register", buildJsonObject {
            put("email", email); put("name", name.trim()); put("masterPasswordHash", k.masterPasswordHash); put("masterPasswordHint", null as String?)
            put("key", k.encryptedUserKey); put("kdf", 0); put("kdfIterations", 600_000)
            putJsonObject("userAsymmetricKeys") { put("publicKey", k.keys.public); put("encryptedPrivateKey", k.keys.private) }
            if (invite != null) { put("orgInviteToken", invite.token); put("organizationUserId", invite.memberId) }
            if (mailToken != null) put("emailVerificationToken", mailToken)
        }.toString(), auth = false)
        signIn(email, password, null)
    }

    // Family

    private suspend fun myPublicKey(): String = publicKey ?: api.obj("GET", "/api/users/${store.account?.userId}/public-key").str("publicKey").orEmpty().also { publicKey = it }

    /** A new family with its first shared vault; this account is its organizer. */
    suspend fun createFamily(name: String, firstVault: String) {
        val k = azetFamilyMake(myPublicKey(), firstVault)
        api.raw("POST", "/api/organizations", buildJsonObject {
            put("name", name.trim()); put("billingEmail", email.orEmpty()); put("planType", 11); put("key", k.ownerKey)
            putJsonObject("keys") { put("publicKey", k.publicKey); put("encryptedPrivateKey", k.encryptedPrivateKey) }
            put("collectionName", k.encryptedVaultName)
        }.toString())
        sync()
    }

    suspend fun members(f: Family): List<Member> = (api.obj("GET", "/api/organizations/${f.id}/users")["data"] as? JsonArray).orEmpty().mapNotNull { it.obj() }.map { m ->
        Member(m.str("id").orEmpty(), m.str("userId"), m.str("email").orEmpty(), m.str("displayName") ?: m.str("name") ?: m.str("email").orEmpty(),
            m.int("azetRole") ?: 2, m.int("status") ?: 0, m.str("publicKey"), m["resetPasswordEnrolled"]?.let { runCatching { it.jsonPrimitive.booleanOrNull }.getOrNull() } ?: false,
            (m["collections"] as? JsonArray).orEmpty().mapNotNull { it.obj() }.associate { it.str("id").orEmpty() to (runCatching { it["readOnly"]?.jsonPrimitive?.booleanOrNull }.getOrNull() ?: false) })
    }

    private fun access(vaults: Map<String, Boolean>) = buildJsonArray { vaults.forEach { (id, ro) -> add(buildJsonObject { put("id", id); put("readOnly", ro) }) } }

    /** Returns the link to send (KakaoTalk, text). The token is after the "#", so it never reaches web logs. */
    suspend fun invite(f: Family, email: String, name: String, role: Int, vaults: Map<String, Boolean>): String {
        val r = api.obj("POST", "/api/organizations/${f.id}/users/invite", buildJsonObject {
            putJsonArray("emails") { add(kotlinx.serialization.json.JsonPrimitive(email.trim().lowercase())) }
            put("type", role); put("displayName", name.trim()); put("collections", access(vaults))
        }.toString())
        val d = (r["data"] as? JsonArray)?.firstOrNull().obj()
        return inviteLink(f.id, d?.str("id").orEmpty(), d?.str("token").orEmpty())
    }

    suspend fun reinvite(f: Family, m: Member): String =
        inviteLink(f.id, m.id, api.obj("POST", "/api/organizations/${f.id}/users/${m.id}/reinvite").str("token").orEmpty())

    /** Who invited, which family and which address, read with the link alone. */
    suspend fun preview(i: Invite): Invite {
        val r = api.obj("GET", "/api/azet/invites/${i.memberId}/${i.token}", auth = false)
        return i.copy(email = r.str("email"), displayName = r.str("displayName"), familyName = r.str("organizationName"), invitedBy = r.str("invitedBy"))
    }

    /** Joins. With `recovery` the family organizer can later set a new password for this account (the user key is
     *  wrapped to the family's public key), which also lets them open this vault: only when the person said yes.
     *  Returns false when recovery was asked for but the account password was not typed in this session. */
    suspend fun accept(i: Invite, recovery: Boolean): Boolean {
        api.raw("POST", "/api/organizations/${i.familyId}/users/${i.memberId}/accept", buildJsonObject { put("token", i.token) }.toString())
        var enrolled = !recovery
        val pw = lastPassword; val a = store.account
        if (recovery && pw != null && a != null) {
            val pub = api.obj("GET", "/api/organizations/${i.familyId}/public-key").str("publicKey").orEmpty()
            if (pub.isNotEmpty()) {
                val reset = c().crypto().enrollAdminPasswordReset(pub)
                val hash = c().auth().hashPassword(a.email, pw, kdf(a), HashPurpose.SERVER_AUTHORIZATION)
                api.raw("PUT", "/api/organizations/${i.familyId}/users/${a.userId}/reset-password-enrollment",
                    buildJsonObject { put("resetPasswordKey", reset); put("masterPasswordHash", hash) }.toString())
                enrolled = true
            }
        }
        sync(); return enrolled
    }

    /** The five words both people read out loud before the organizer hands over the family key. */
    fun fingerprint(m: Member): String = runCatching { c().platform().fingerprint(FingerprintRequest(m.userId.orEmpty(), m.publicKey.orEmpty())) }.getOrDefault("")
    fun myFingerprint(): String = runCatching { c().platform().userFingerprint(store.account?.userId.orEmpty()) }.getOrDefault("")

    /** Lets a member in: the family key wrapped to their public key. */
    suspend fun confirm(f: Family, m: Member) {
        val key = orgKeys[f.id] ?: error("no family key"); val pub = m.publicKey ?: error("no public key")
        api.raw("POST", "/api/organizations/${f.id}/users/${m.id}/confirm", buildJsonObject { put("key", azetFamilyWrap(key, pub)) }.toString())
    }

    suspend fun removeMember(f: Family, m: Member) { api.raw("DELETE", "/api/organizations/${f.id}/users/${m.id}") }

    /** A new shared vault; `access` is member id → read only. */
    suspend fun createVault(f: Family, name: String, access: Map<String, Boolean>) {
        val key = orgKeys[f.id] ?: error("no family key")
        api.raw("POST", "/api/organizations/${f.id}/collections", buildJsonObject {
            put("name", azetFamilyEncrypt(key, name.trim())); put("travelSafe", false); put("users", access(access))
        }.toString())
        sync()
    }

    /** A sign-in another app or site just submitted: updates the password of the same username there, else adds a login. */
    suspend fun saveSignIn(target: String, isWeb: Boolean, user: String?, pass: String, appCert: String? = null): String {
        val same = matches(target, isWeb).firstOrNull { (it.subtitle.ifEmpty { null }) == user }
        if (same != null) {
            val v = view(same.id!!)
            if (v.login?.password == pass) return v.id!!
            val now = Instant.now()
            val history = v.login?.password?.let { listOf(com.bitwarden.vault.PasswordHistoryView(it, now)) + v.passwordHistory.orEmpty() }?.take(5)
            return save(v.copy(login = v.login?.copy(password = pass, passwordRevisionDate = now), passwordHistory = history ?: v.passwordHistory, revisionDate = now))
        }
        // A sign-in saved from an app remembers the app's signing certificate (see AppLinks).
        val fields = appCert?.let { listOf(com.bitwarden.vault.FieldView(name = AppLinks.CERT_FIELD, value = it, type = com.bitwarden.vault.FieldType.TEXT, linkedId = null)) }
        return save(newLogin(target.removePrefix("www."), user, pass, if (isWeb) "https://$target" else "androidapp://$target").copy(fields = fields))
    }

    /** Adds logins from a CSV export; returns how many were saved. */
    suspend fun importLogins(list: List<Csv.Login>): Int {
        var n = 0
        for (l in list) {
            val view = newLogin(l.name, l.username, l.password, l.url, l.totp).copy(notes = l.notes)
            api.obj("POST", "/api/ciphers", azetCipherRequestJson(c().vault().ciphers().encrypt(view))); n++
        }
        sync(); return n
    }

    /** Saves the items of an export file (ExportFile.items) that are not here yet (same kind, name and user name);
     *  returns how many were saved and how many were already here. Passkeys and password history are not in the file's items. */
    suspend fun importItems(list: List<CipherView>): Pair<Int, Int> {
        val have = items.map { Triple(it.kind() == Kind.Login, it.name, if (it.kind() == Kind.Login) it.subtitle else "") }.toSet()
        val fresh = list.filter { Triple(it.type == CipherType.LOGIN, it.name, if (it.type == CipherType.LOGIN) it.login?.username.orEmpty() else "") !in have }
        for (v in fresh) api.obj("POST", "/api/ciphers", azetCipherRequestJson(c().vault().ciphers().encrypt(v)))
        sync(); return fresh.size to list.size - fresh.size
    }

    /** The person's own items (not family vaults) as a file only this password opens (Samsung Pass: export to the phone). */
    suspend fun exportEncrypted(password: String): String {
        val text = store.syncJson ?: api.raw("GET", "/api/sync?excludeDomains=true")
        val mine = ciphers.values.filter { it.organizationId == null && it.deletedDate == null }
        return c().exporters().exportVault(com.bitwarden.sdk.azetFoldersFromJson(text), mine, com.bitwarden.exporters.ExportFormat.EncryptedJson(password))
    }

    data class Device(val name: String, val type: Int, val created: String?, val current: Boolean)
    suspend fun devices(): List<Device> = (api.obj("GET", "/api/devices")["data"] as? JsonArray).orEmpty().map { d ->
        val o = d.jsonObject
        Device(o["name"]?.jsonPrimitive?.contentOrNull ?: "", o["type"]?.jsonPrimitive?.intOrNull ?: -1, o["creationDate"]?.jsonPrimitive?.contentOrNull?.take(10),
            o["identifier"]?.jsonPrimitive?.contentOrNull == store.deviceId)
    }

    // Passkeys for other apps and browsers: the SDK's FIDO2 client makes the key and signs; this is the vault behind it.
    private fun fido2() = c().platform().fido2()

    /** The passkeys saved for a site (its relying-party id). */
    suspend fun passkeys(rpId: String): List<Fido2CredentialAutofillView> = items.filter { it.hasPasskey() }
        .flatMap { m -> runCatching { fido2().decryptFido2AutofillCredentials(view(m.id!!)) }.getOrDefault(emptyList()) }.filter { it.rpId == rpId }

    private class PasskeyStore : Fido2CredentialStore {
        override suspend fun findCredentials(ids: List<ByteArray>?, ripId: String, userHandle: ByteArray?): List<CipherView> =
            items.filter { it.hasPasskey() }.mapNotNull { runCatching { view(it.id!!) }.getOrNull() }.filter { v ->
                fido2().decryptFido2AutofillCredentials(v).any { f -> f.rpId == ripId && (ids == null || ids.any { it.contentEquals(f.credentialId) }) &&
                    (userHandle == null || userHandle.contentEquals(f.userHandle)) }
            }
        override suspend fun allCredentials(): List<CipherListView> = items.filter { it.hasPasskey() }
        override suspend fun saveCredential(cred: EncryptionContext) {
            val id = cred.cipher.id; val body = azetCipherRequestJson(cred)
            if (id != null) api.obj("PUT", "/api/ciphers/$id", body) else api.obj("POST", "/api/ciphers", body)
            sync()
        }
    }

    /** The person already unlocked AZET Pass (account password or fingerprint) on the screen that calls this, so the user is verified. */
    private class PasskeyUi(private val cipherId: String?) : Fido2UserInterface {
        override suspend fun checkUser(options: CheckUserOptions, hint: UiHint) = CheckUserResult(true, true)
        override suspend fun pickCredentialForAuthentication(availableCredentials: List<CipherView>) =
            CipherViewWrapper(availableCredentials.firstOrNull { it.id == cipherId } ?: availableCredentials.first())
        /** The passkey goes on the login already saved for this site and user name, else on a new login. */
        override suspend fun checkUserAndPickCredentialForCreation(options: CheckUserOptions, newCredential: Fido2CredentialNewView): CheckUserAndPickCredentialForCreationResult {
            val same = matches(newCredential.rpId).firstOrNull { it.subtitle == newCredential.userName.orEmpty() && !it.hasPasskey() }
            val cipher = same?.let { view(it.id!!) } ?: newLogin(newCredential.rpName ?: newCredential.rpId, newCredential.userName, null, "https://${newCredential.rpId}")
            return CheckUserAndPickCredentialForCreationResult(CipherViewWrapper(cipher), CheckUserResult(true, true))
        }
        override fun isVerificationEnabled() = true
    }

    suspend fun passkeyRegister(origin: Origin, requestJson: String, clientData: ClientData): PublicKeyCredentialAuthenticatorAttestationResponse =
        fido2().client(PasskeyUi(null), PasskeyStore()).register(origin, requestJson, clientData)

    suspend fun passkeyAuthenticate(origin: Origin, requestJson: String, clientData: ClientData, cipherId: String?): PublicKeyCredentialAuthenticatorAssertionResponse =
        fido2().client(PasskeyUi(cipherId), PasskeyStore()).authenticate(origin, requestJson, clientData)

    suspend fun trash(id: String) { api.raw("PUT", "/api/ciphers/$id/delete"); sync() }

    fun totp(key: String): TotpResponse? = runCatching { c().vault().generateTotp(key, null) }.getOrNull()

    fun password(length: Int = 20, special: Boolean = true): String = c().generators().password(PasswordGeneratorRequest(
        lowercase = true, uppercase = true, numbers = true, special = special, length = length.toUByte(), avoidAmbiguous = true,
        minLowercase = null, minUppercase = null, minNumber = null, minSpecial = null))

    /** 0..4, the same measure the iPhone app and the extension show. */
    fun strength(password: String): Int = c().auth().passwordStrength(password, email.orEmpty(), emptyList()).toInt()
    fun passphrase(): String = c().generators().passphrase(PassphraseGeneratorRequest(4u, "-", true, true))

    /** A text Send link (encrypted; the key is only in the link). */
    suspend fun sendText(name: String, text: String, days: Int, oneView: Boolean): String {
        val end = Instant.now().plusSeconds(if (days == 0) 3600L else days * 86_400L)
        val v = SendView(id = null, accessId = null, name = name, notes = null, key = null, newPassword = null, hasPassword = false, type = SendType.TEXT,
            file = null, text = SendTextView(text, true), maxAccessCount = if (oneView) 1u else null, accessCount = 0u, disabled = false, hideEmail = true,
            revisionDate = Instant.now(), deletionDate = end, expirationDate = end, emails = emptyList(), authType = AuthType.NONE)
        // azetSendRequestJson wants an id (it builds SendWithIdRequestModel), so a new Send's body is written here.
        val e = c().sends().encrypt(v)
        val q = { s: String? -> if (s == null) "null" else kotlinx.serialization.json.JsonPrimitive(s).toString() }
        val body = """{"type":0,"name":${q(e.name)},"notes":${q(e.notes)},"key":${q(e.key)},"text":{"text":${q(e.text?.text)},"hidden":true},""" +
            """"maxAccessCount":${e.maxAccessCount ?: "null"},"deletionDate":${q(e.deletionDate.toString())},"expirationDate":${q(e.expirationDate?.toString())},""" +
            """"disabled":false,"hideEmail":true,"password":null,"file":null}"""
        val made = azetSendFromJson(api.raw("POST", "/api/sends", body))
        val key = c().sends().decrypt(made).key.orEmpty().replace('+', '-').replace('/', '_').trimEnd('=')
        return "$SERVER/#/send/${made.accessId}/$key"
    }

    /** Logins saved for this site (web = true: a host, compared by its registered part) or saved from this app
     *  (web = false: the package name, exactly). A package name is never read as a web address: anyone can publish an
     *  app named "login.bank.com". */
    fun matches(domainOrPackage: String, web: Boolean = true): List<CipherListView> {
        val target = domainOrPackage.lowercase()
        return items.filter { v ->
            if (v.reprompt != CipherRepromptType.NONE) return@filter false // asks for the password again: opened in the app, never offered
            val l = (v.type as? CipherListViewType.Login)?.v1 ?: return@filter false
            l.uris.orEmpty().any { u ->
                val s = u.uri ?: return@any false
                if (s.startsWith("androidapp://")) !web && s.removePrefix("androidapp://") == target
                else web && runCatching { java.net.URI(if ("://" in s) s else "https://$s").host }.getOrNull()?.let { siteOf(it) == siteOf(target) } == true
            }
        }
    }

    fun newLogin(name: String, username: String?, password: String?, uri: String?, totp: String? = null) = CipherView(
        id = null, organizationId = null, folderId = null, collectionIds = emptyList(), key = null, name = name, notes = null, type = CipherType.LOGIN,
        login = LoginView(username, password, null, uri?.let { listOf(LoginUriView(it, null, null)) }, totp, null, null),
        identity = null, card = null, secureNote = null, sshKey = null, bankAccount = null, driversLicense = null, passport = null,
        favorite = false, reprompt = CipherRepromptType.NONE, organizationUseTotp = true, edit = true, permissions = null, viewPassword = true,
        localData = null, attachments = null, attachmentDecryptionFailures = null, fields = null, passwordHistory = null,
        creationDate = Instant.now(), deletedDate = null, revisionDate = Instant.now(), archivedDate = null)

    private fun kotlinx.serialization.json.JsonElement?.obj(): JsonObject? = this as? JsonObject
    private fun JsonObject.str(k: String): String? = runCatching { this[k]?.jsonPrimitive?.contentOrNull }.getOrNull()
    private fun JsonObject.int(k: String): Int? = runCatching { this[k]?.jsonPrimitive?.intOrNull }.getOrNull()

    private fun jwtSubject(jwt: String?): String? = runCatching {
        val part = jwt!!.split(".")[1]
        json.parseToJsonElement(String(android.util.Base64.decode(part, android.util.Base64.URL_SAFE or android.util.Base64.NO_PADDING or android.util.Base64.NO_WRAP)))
            .jsonObject["sub"]?.jsonPrimitive?.content
    }.getOrNull()
}
