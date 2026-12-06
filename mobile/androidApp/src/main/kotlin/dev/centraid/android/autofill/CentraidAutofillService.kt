package dev.centraid.android.autofill

import android.app.PendingIntent
import android.app.assist.AssistStructure
import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.CancellationSignal
import android.service.autofill.AutofillService
import android.service.autofill.Dataset
import android.service.autofill.FillCallback
import android.service.autofill.FillRequest
import android.service.autofill.FillResponse
import android.service.autofill.SaveCallback
import android.service.autofill.SaveInfo
import android.service.autofill.SaveRequest
import android.text.InputType
import android.view.View
import android.view.autofill.AutofillId
import android.view.autofill.AutofillValue
import android.widget.RemoteViews
import androidx.annotation.RequiresApi
import dev.centraid.android.MainActivity
import dev.centraid.android.R
import dev.centraid.android.session.AppSession
import dev.centraid.design.KitWords
import java.net.URI
import java.util.Locale

internal enum class LockerUrlMatchMode(val wire: String) {
    DOMAIN("domain"),
    HOST("host"),
    STARTS_WITH("starts_with"),
    EXACT("exact"),
    REGEX("regex"),
    NEVER("never");

    companion object {
        fun fromRaw(raw: String?): LockerUrlMatchMode =
            when (raw?.trim()?.lowercase(Locale.ROOT)) {
                null, "", "domain" -> DOMAIN
                "host" -> HOST
                "starts_with" -> STARTS_WITH
                "exact" -> EXACT
                "regex" -> REGEX
                "never" -> NEVER
                else -> DOMAIN
            }
    }
}

internal data class LockerAutofillUrl(
    val url: String,
    val matchMode: LockerUrlMatchMode = LockerUrlMatchMode.DOMAIN,
)

internal data class LockerPasskeyMeta(
    val rpId: String,
    val rpName: String? = null,
    val userName: String? = null,
    val displayName: String? = null,
    val signCount: Long = 0L,
)

internal data class LockerAutofillItem(
    val id: String,
    val title: String,
    val username: String? = null,
    val secret: String? = null,
    val otpCode: String? = null,
    val cardNumber: String? = null,
    val cardExpiry: String? = null,
    val cardCvv: String? = null,
    val urls: List<LockerAutofillUrl> = emptyList(),
    val passkey: LockerPasskeyMeta? = null,
    val reprompt: Boolean = false,
)

internal enum class AutofillFieldRole {
    USERNAME,
    PASSWORD,
    OTP,
    EMAIL,
    CREDIT_CARD_NUMBER,
    CREDIT_CARD_EXPIRY,
    CREDIT_CARD_CVV,
    PASSKEY,
}

internal data class ParsedFillContext(
    val webDomain: String? = null,
    val webScheme: String? = null,
    val packageName: String? = null,
) {
    fun candidateOrigins(): List<String> = buildList {
        val domain = webDomain?.trim()?.lowercase(Locale.ROOT)?.takeIf { it.isNotEmpty() }
        if (domain != null) {
            val scheme = webScheme?.trim()?.lowercase(Locale.ROOT)?.takeIf { it.isNotEmpty() } ?: "https"
            add("$scheme://$domain")
        }
        val pkg = packageName?.trim()?.lowercase(Locale.ROOT)?.takeIf { it.isNotEmpty() }
        if (pkg != null) {
            add("androidapp://$pkg")
        }
    }
}

internal sealed class CredentialLookupResult {
    data class Ready(val items: List<LockerAutofillItem>) : CredentialLookupResult()
    data class Locked(val reason: String = "locked") : CredentialLookupResult()
    object Unavailable : CredentialLookupResult()
}

internal interface AutofillCredentialSource {
    fun lookup(context: ParsedFillContext): CredentialLookupResult
}

internal object AppSessionAutofillSource : AutofillCredentialSource {
    override fun lookup(context: ParsedFillContext): CredentialLookupResult =
        when (AppSession.current.value) {
            is AppSession.Open -> CredentialLookupResult.Unavailable
            is AppSession.Locked, null -> CredentialLookupResult.Locked()
        }
}

internal object LockerUrlMatcher {
    private const val MAX_REGEX_LENGTH = 256
    private val TWO_LABEL_SUFFIXES = setOf(
        "co.uk", "org.uk", "ac.uk", "gov.uk", "me.uk",
        "com.au", "net.au", "org.au", "edu.au",
        "co.jp", "ne.jp", "or.jp", "ac.jp",
        "co.nz", "org.nz", "net.nz",
        "co.in", "org.in", "net.in", "firm.in", "gen.in",
        "com.br", "org.br", "net.br",
        "com.cn", "org.cn", "net.cn",
        "co.kr", "or.kr",
        "co.za", "org.za",
        "com.sg", "org.sg",
        "com.mx", "com.hk", "com.tw",
    )

    fun matchesItem(context: ParsedFillContext, item: LockerAutofillItem): Boolean {
        val targets = context.candidateOrigins()
        if (targets.isEmpty()) return false
        if (item.urls.any { stored -> targets.any { target -> matchesUrl(target, stored) } }) {
            return true
        }
        val passkey = item.passkey ?: return false
        return matchesPasskeyRpId(context.webDomain, passkey.rpId)
    }

    fun matchesPasskeyRpId(webDomain: String?, rpId: String): Boolean {
        val host = webDomain?.trim()?.lowercase(Locale.ROOT)?.takeIf { it.isNotEmpty() } ?: return false
        val rp = rpId.trim().lowercase(Locale.ROOT).takeIf { it.isNotEmpty() } ?: return false
        return host == rp || host.endsWith(".$rp")
    }

    fun matchesUrl(target: String, stored: LockerAutofillUrl): Boolean {
        val storedRaw = stored.url.trim()
        if (storedRaw.isEmpty()) return false
        return when (stored.matchMode) {
            LockerUrlMatchMode.NEVER -> false
            LockerUrlMatchMode.REGEX -> {
                if (storedRaw.length > MAX_REGEX_LENGTH) false
                else runCatching { Regex(storedRaw).containsMatchIn(target) }.getOrDefault(false)
            }
            LockerUrlMatchMode.STARTS_WITH -> {
                val targetNorm = normalizeUrlString(target)
                val storedNorm = normalizeUrlString(storedRaw)
                targetNorm.startsWith(storedNorm, ignoreCase = true)
            }
            LockerUrlMatchMode.EXACT -> {
                val targetUri = parseUri(target) ?: return false
                val storedUri = parseUri(storedRaw) ?: return false
                normalizedComparableUrl(targetUri) == normalizedComparableUrl(storedUri)
            }
            LockerUrlMatchMode.HOST -> {
                val targetUri = parseUri(target) ?: return false
                val storedUri = parseUri(storedRaw) ?: return false
                if (targetUri.scheme.equals("androidapp", ignoreCase = true) ||
                    storedUri.scheme.equals("androidapp", ignoreCase = true)
                ) {
                    androidAppPackage(targetUri) != null &&
                        androidAppPackage(targetUri) == androidAppPackage(storedUri)
                } else {
                    val targetHost = normalizedHost(targetUri) ?: return false
                    val storedHost = normalizedHost(storedUri) ?: return false
                    targetHost == storedHost
                }
            }
            LockerUrlMatchMode.DOMAIN -> {
                val targetUri = parseUri(target) ?: return false
                val storedUri = parseUri(storedRaw) ?: return false
                if (targetUri.scheme.equals("androidapp", ignoreCase = true) ||
                    storedUri.scheme.equals("androidapp", ignoreCase = true)
                ) {
                    androidAppPackage(targetUri) != null &&
                        androidAppPackage(targetUri) == androidAppPackage(storedUri)
                } else {
                    val targetDomain = registrableDomain(normalizedHost(targetUri) ?: return false)
                    val storedDomain = registrableDomain(normalizedHost(storedUri) ?: return false)
                    targetDomain == storedDomain
                }
            }
        }
    }

    internal fun registrableDomain(host: String): String {
        val clean = host.trim().trimEnd('.').lowercase(Locale.ROOT)
        if (clean.isEmpty()) return clean
        val labels = clean.split('.').filter { it.isNotEmpty() }
        if (labels.size <= 2) return labels.joinToString(".")
        val lastTwo = "${labels[labels.size - 2]}.${labels[labels.size - 1]}"
        return if (lastTwo in TWO_LABEL_SUFFIXES && labels.size >= 3) {
            labels.subList(labels.size - 3, labels.size).joinToString(".")
        } else {
            lastTwo
        }
    }

    private fun normalizeUrlString(raw: String): String {
        val trimmed = raw.trim()
        return if ("://" in trimmed) trimmed else "https://$trimmed"
    }

    private fun parseUri(raw: String): URI? =
        runCatching { URI(normalizeUrlString(raw)) }.getOrNull()

    private fun androidAppPackage(uri: URI): String? {
        if (!uri.scheme.equals("androidapp", ignoreCase = true)) return null
        return uri.host?.trim()?.lowercase(Locale.ROOT)?.takeIf { it.isNotEmpty() }
    }

    private fun normalizedHost(uri: URI): String? =
        uri.host?.trim()?.lowercase(Locale.ROOT)?.takeIf { it.isNotEmpty() }

    private fun normalizedComparableUrl(uri: URI): String {
        val scheme = uri.scheme?.lowercase(Locale.ROOT).orEmpty()
        val host = uri.host?.lowercase(Locale.ROOT).orEmpty()
        val port = if (uri.port > 0) ":${uri.port}" else ""
        val path = uri.rawPath.orEmpty().trimEnd('/')
        val query = uri.rawQuery?.let { "?$it" }.orEmpty()
        return "$scheme://$host$port$path$query"
    }
}

@RequiresApi(Build.VERSION_CODES.O)
internal data class ExtractedViewField(
    val id: AutofillId,
    val role: AutofillFieldRole,
    val webDomain: String?,
    val webScheme: String?,
)

@RequiresApi(Build.VERSION_CODES.O)
internal data class ExtractedStructure(
    val context: ParsedFillContext,
    val fields: List<ExtractedViewField>,
)

@RequiresApi(Build.VERSION_CODES.O)
internal object AssistStructureParser {
    private const val MAX_TRAVERSAL_NODES = 4096

    fun parse(structure: AssistStructure): ExtractedStructure {
        val fields = mutableListOf<ExtractedViewField>()
        var detectedWebDomain: String? = null
        var detectedWebScheme: String? = null
        var detectedPackage: String? = structure.activityComponent?.packageName
            ?.trim()?.takeIf { it.isNotEmpty() && it != "android" }
        var visited = 0

        fun visit(node: AssistStructure.ViewNode, inheritedDomain: String?, inheritedScheme: String?) {
            if (visited >= MAX_TRAVERSAL_NODES) return
            visited += 1

            val nodeDomain = node.webDomain?.trim()?.takeIf { it.isNotEmpty() } ?: inheritedDomain
            val nodeScheme = (if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) node.webScheme else null)
                ?.trim()?.takeIf { it.isNotEmpty() } ?: inheritedScheme
            if (detectedWebDomain == null && nodeDomain != null) {
                detectedWebDomain = nodeDomain
                detectedWebScheme = nodeScheme
            }
            if (detectedPackage == null) {
                val idPkg = node.idPackage?.trim()?.takeIf { it.isNotEmpty() && it != "android" }
                if (idPkg != null) detectedPackage = idPkg
            }

            val autofillId = node.autofillId
            val role = classifyNode(node)
            if (autofillId != null && role != null) {
                fields += ExtractedViewField(
                    id = autofillId,
                    role = role,
                    webDomain = nodeDomain,
                    webScheme = nodeScheme,
                )
            }

            for (i in 0 until node.childCount) {
                if (visited >= MAX_TRAVERSAL_NODES) break
                visit(node.getChildAt(i), nodeDomain, nodeScheme)
            }
        }

        for (i in 0 until structure.windowNodeCount) {
            if (visited >= MAX_TRAVERSAL_NODES) break
            val root = structure.getWindowNodeAt(i).rootViewNode ?: continue
            visit(root, null, null)
        }

        return ExtractedStructure(
            context = ParsedFillContext(
                webDomain = detectedWebDomain,
                webScheme = detectedWebScheme,
                packageName = detectedPackage,
            ),
            fields = fields,
        )
    }

    internal fun classifyNode(node: AssistStructure.ViewNode): AutofillFieldRole? {
        val hints = node.autofillHints.orEmpty()
            .mapNotNull { it?.trim()?.lowercase(Locale.ROOT) }
        for (hint in hints) {
            roleFromHint(hint)?.let { return it }
        }

        val htmlAttrs = node.htmlInfo?.attributes.orEmpty()
        var htmlType: String? = null
        var htmlName: String? = null
        var htmlAutocomplete: String? = null
        for (pair in htmlAttrs) {
            when (pair.first?.lowercase(Locale.ROOT)) {
                "type" -> htmlType = pair.second?.lowercase(Locale.ROOT)
                "name", "id" -> htmlName = pair.second?.lowercase(Locale.ROOT)
                "autocomplete" -> htmlAutocomplete = pair.second?.lowercase(Locale.ROOT)
            }
        }
        htmlAutocomplete?.let { ac ->
            roleFromHint(ac)?.let { return it }
            if ("one-time-code" in ac) return AutofillFieldRole.OTP
            if ("current-password" in ac || "new-password" in ac) return AutofillFieldRole.PASSWORD
            if ("webauthn" in ac) return AutofillFieldRole.PASSKEY
        }
        when (htmlType) {
            "password" -> return AutofillFieldRole.PASSWORD
            "email" -> return AutofillFieldRole.EMAIL
        }

        if (node.autofillType == View.AUTOFILL_TYPE_NONE) return null

        val variation = node.inputType and InputType.TYPE_MASK_VARIATION
        val inputClass = node.inputType and InputType.TYPE_MASK_CLASS
        if (inputClass == InputType.TYPE_CLASS_TEXT && (
                variation == InputType.TYPE_TEXT_VARIATION_PASSWORD ||
                    variation == InputType.TYPE_TEXT_VARIATION_WEB_PASSWORD ||
                    variation == InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD
                )
        ) {
            return AutofillFieldRole.PASSWORD
        }
        if (inputClass == InputType.TYPE_CLASS_NUMBER && variation == InputType.TYPE_NUMBER_VARIATION_PASSWORD) {
            return AutofillFieldRole.PASSWORD
        }

        val textHints = listOfNotNull(node.idEntry, node.hint, htmlName)
            .joinToString(" ")
            .lowercase(Locale.ROOT)
        if (textHints.isNotBlank()) {
            when {
                "passkey" in textHints || "webauthn" in textHints -> return AutofillFieldRole.PASSKEY
                "totp" in textHints || "otp" in textHints || "2fa" in textHints ||
                    "verification_code" in textHints -> return AutofillFieldRole.OTP
                "cvv" in textHints || "cvc" in textHints -> return AutofillFieldRole.CREDIT_CARD_CVV
                "password" in textHints || "passcode" in textHints -> return AutofillFieldRole.PASSWORD
                "email" in textHints -> return AutofillFieldRole.EMAIL
                "username" in textHints || "userid" in textHints || "login" in textHints ->
                    return AutofillFieldRole.USERNAME
            }
        }

        if (inputClass == InputType.TYPE_CLASS_TEXT && variation == InputType.TYPE_TEXT_VARIATION_EMAIL_ADDRESS) {
            return AutofillFieldRole.EMAIL
        }
        return null
    }

    private fun roleFromHint(hint: String): AutofillFieldRole? = when (hint) {
        "passkey", "credential", "webauthn" -> AutofillFieldRole.PASSKEY
        View.AUTOFILL_HINT_PASSWORD, "newpassword", "new-password" -> AutofillFieldRole.PASSWORD
        View.AUTOFILL_HINT_USERNAME -> AutofillFieldRole.USERNAME
        View.AUTOFILL_HINT_EMAIL_ADDRESS -> AutofillFieldRole.EMAIL
        "2faappotpcode", "smsotpcode", "otp", "totp" -> AutofillFieldRole.OTP
        View.AUTOFILL_HINT_CREDIT_CARD_NUMBER -> AutofillFieldRole.CREDIT_CARD_NUMBER
        View.AUTOFILL_HINT_CREDIT_CARD_EXPIRATION_DATE -> AutofillFieldRole.CREDIT_CARD_EXPIRY
        View.AUTOFILL_HINT_CREDIT_CARD_SECURITY_CODE -> AutofillFieldRole.CREDIT_CARD_CVV
        else -> null
    }
}

internal data class AutofillNodeSnapshot(
    val webDomain: String? = null,
    val webScheme: String? = null,
    val packageName: String? = null,
    val autofillHints: List<String> = emptyList(),
    val htmlType: String? = null,
    val htmlName: String? = null,
    val htmlAutocomplete: String? = null,
    val inputType: Int = 0,
    val autofillType: Int = View.AUTOFILL_TYPE_TEXT,
    val idEntry: String? = null,
    val hint: String? = null,
    val children: List<AutofillNodeSnapshot> = emptyList(),
)

internal data class ClassifiedSnapshotField(
    val index: Int,
    val role: AutofillFieldRole,
)

internal data class ParsedSnapshotStructure(
    val context: ParsedFillContext,
    val fields: List<ClassifiedSnapshotField>,
)

internal object SnapshotStructureParser {
    private const val MAX_TRAVERSAL_NODES = 4096

    fun parse(roots: List<AutofillNodeSnapshot>, activityPackage: String? = null): ParsedSnapshotStructure {
        val fields = mutableListOf<ClassifiedSnapshotField>()
        var detectedWebDomain: String? = null
        var detectedWebScheme: String? = null
        var detectedPackage: String? = activityPackage?.trim()?.takeIf { it.isNotEmpty() && it != "android" }
        var visited = 0

        fun visit(node: AutofillNodeSnapshot, inheritedDomain: String?, inheritedScheme: String?) {
            if (visited >= MAX_TRAVERSAL_NODES) return
            val nodeIndex = visited
            visited += 1

            val nodeDomain = node.webDomain?.trim()?.takeIf { it.isNotEmpty() } ?: inheritedDomain
            val nodeScheme = node.webScheme?.trim()?.takeIf { it.isNotEmpty() } ?: inheritedScheme
            if (detectedWebDomain == null && nodeDomain != null) {
                detectedWebDomain = nodeDomain
                detectedWebScheme = nodeScheme
            }
            if (detectedPackage == null) {
                val idPkg = node.packageName?.trim()?.takeIf { it.isNotEmpty() && it != "android" }
                if (idPkg != null) detectedPackage = idPkg
            }
            classify(node)?.let { role ->
                fields += ClassifiedSnapshotField(index = nodeIndex, role = role)
            }
            for (child in node.children) {
                if (visited >= MAX_TRAVERSAL_NODES) break
                visit(child, nodeDomain, nodeScheme)
            }
        }

        for (root in roots) {
            if (visited >= MAX_TRAVERSAL_NODES) break
            visit(root, null, null)
        }

        return ParsedSnapshotStructure(
            context = ParsedFillContext(
                webDomain = detectedWebDomain,
                webScheme = detectedWebScheme,
                packageName = detectedPackage,
            ),
            fields = fields,
        )
    }

    internal fun classify(node: AutofillNodeSnapshot): AutofillFieldRole? {
        for (rawHint in node.autofillHints) {
            roleFromHint(rawHint.trim().lowercase(Locale.ROOT))?.let { return it }
        }
        node.htmlAutocomplete?.lowercase(Locale.ROOT)?.let { ac ->
            roleFromHint(ac)?.let { return it }
            if ("one-time-code" in ac) return AutofillFieldRole.OTP
            if ("current-password" in ac || "new-password" in ac) return AutofillFieldRole.PASSWORD
            if ("webauthn" in ac) return AutofillFieldRole.PASSKEY
        }
        when (node.htmlType?.lowercase(Locale.ROOT)) {
            "password" -> return AutofillFieldRole.PASSWORD
            "email" -> return AutofillFieldRole.EMAIL
        }
        if (node.autofillType == View.AUTOFILL_TYPE_NONE) return null

        val variation = node.inputType and InputType.TYPE_MASK_VARIATION
        val inputClass = node.inputType and InputType.TYPE_MASK_CLASS
        if (inputClass == InputType.TYPE_CLASS_TEXT && (
                variation == InputType.TYPE_TEXT_VARIATION_PASSWORD ||
                    variation == InputType.TYPE_TEXT_VARIATION_WEB_PASSWORD ||
                    variation == InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD
                )
        ) {
            return AutofillFieldRole.PASSWORD
        }
        if (inputClass == InputType.TYPE_CLASS_NUMBER && variation == InputType.TYPE_NUMBER_VARIATION_PASSWORD) {
            return AutofillFieldRole.PASSWORD
        }

        val textHints = listOfNotNull(node.idEntry, node.hint, node.htmlName)
            .joinToString(" ")
            .lowercase(Locale.ROOT)
        if (textHints.isNotBlank()) {
            when {
                "passkey" in textHints || "webauthn" in textHints -> return AutofillFieldRole.PASSKEY
                "totp" in textHints || "otp" in textHints || "2fa" in textHints ||
                    "verification_code" in textHints -> return AutofillFieldRole.OTP
                "cvv" in textHints || "cvc" in textHints -> return AutofillFieldRole.CREDIT_CARD_CVV
                "password" in textHints || "passcode" in textHints -> return AutofillFieldRole.PASSWORD
                "email" in textHints -> return AutofillFieldRole.EMAIL
                "username" in textHints || "userid" in textHints || "login" in textHints ->
                    return AutofillFieldRole.USERNAME
            }
        }
        if (inputClass == InputType.TYPE_CLASS_TEXT && variation == InputType.TYPE_TEXT_VARIATION_EMAIL_ADDRESS) {
            return AutofillFieldRole.EMAIL
        }
        return null
    }

    private fun roleFromHint(hint: String): AutofillFieldRole? = when (hint) {
        "passkey", "credential", "webauthn" -> AutofillFieldRole.PASSKEY
        View.AUTOFILL_HINT_PASSWORD, "newpassword", "new-password" -> AutofillFieldRole.PASSWORD
        View.AUTOFILL_HINT_USERNAME -> AutofillFieldRole.USERNAME
        View.AUTOFILL_HINT_EMAIL_ADDRESS -> AutofillFieldRole.EMAIL
        "2faappotpcode", "smsotpcode", "otp", "totp" -> AutofillFieldRole.OTP
        View.AUTOFILL_HINT_CREDIT_CARD_NUMBER -> AutofillFieldRole.CREDIT_CARD_NUMBER
        View.AUTOFILL_HINT_CREDIT_CARD_EXPIRATION_DATE -> AutofillFieldRole.CREDIT_CARD_EXPIRY
        View.AUTOFILL_HINT_CREDIT_CARD_SECURITY_CODE -> AutofillFieldRole.CREDIT_CARD_CVV
        else -> null
    }
}

internal data class DatasetPlan(
    val itemId: String,
    val title: String,
    val subtitle: String?,
    val requiresReprompt: Boolean,
    val fieldValues: Map<AutofillFieldRole, String>,
    val eligibleRoles: Set<AutofillFieldRole>,
    val passkey: LockerPasskeyMeta? = null,
)

internal sealed class FillPlan {
    object None : FillPlan()
    object UnlockRequired : FillPlan()
    data class Datasets(val items: List<DatasetPlan>) : FillPlan()
}

@RequiresApi(Build.VERSION_CODES.O)
public class CentraidAutofillService : AutofillService() {
    internal var credentialSource: AutofillCredentialSource = AppSessionAutofillSource

    override fun onFillRequest(
        request: FillRequest,
        cancellationSignal: CancellationSignal,
        callback: FillCallback,
    ) {
        if (cancellationSignal.isCanceled) return
        val latest = request.fillContexts.lastOrNull()?.structure
        if (latest == null) {
            callback.onSuccess(null)
            return
        }
        callback.onSuccess(buildFillResponse(this, latest))
    }

    override fun onSaveRequest(request: SaveRequest, callback: SaveCallback) {
        // Centraid keeps the phone vault single-writer inside MainActivity's CentraidCore handle.
        callback.onSuccess()
    }

    internal fun buildFillResponse(context: Context, structure: AssistStructure): FillResponse? =
        buildFillResponse(context, AssistStructureParser.parse(structure))

    internal fun planFill(
        context: ParsedFillContext,
        roles: List<AutofillFieldRole>,
        source: AutofillCredentialSource = credentialSource,
    ): FillPlan {
        if (roles.isEmpty()) return FillPlan.None
        return when (val lookup = source.lookup(context)) {
            CredentialLookupResult.Unavailable -> FillPlan.None
            is CredentialLookupResult.Locked -> FillPlan.UnlockRequired
            is CredentialLookupResult.Ready -> {
                val distinctRoles = roles.distinct()
                val planned = lookup.items
                    .filter { LockerUrlMatcher.matchesItem(context, it) }
                    .mapNotNull { item -> planDataset(item, distinctRoles) }
                if (planned.isEmpty()) FillPlan.None else FillPlan.Datasets(planned)
            }
        }
    }

    internal fun buildFillResponse(context: Context, extracted: ExtractedStructure): FillResponse? {
        if (extracted.fields.isEmpty()) return null
        return when (val plan = planFill(extracted.context, extracted.fields.map { it.role })) {
            FillPlan.None -> null
            FillPlan.UnlockRequired -> {
                val ids = extracted.fields.map { it.id }.toTypedArray()
                val presentation = buildPresentation(context, "Centraid", KitWords.OPEN_CENTRAID)
                val authIntent = PendingIntent.getActivity(
                    context,
                    REQUEST_CODE_UNLOCK,
                    Intent(context, MainActivity::class.java).apply {
                        putExtra(EXTRA_AUTOFILL_UNLOCK, true)
                    },
                    PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
                )
                FillResponse.Builder()
                    .setAuthentication(ids, authIntent.intentSender, presentation)
                    .build()
            }
            is FillPlan.Datasets -> {
                val builder = FillResponse.Builder()
                var addedCount = 0
                plan.items.forEachIndexed { index, itemPlan ->
                    buildDataset(context, extracted.fields, itemPlan, index)?.let {
                        builder.addDataset(it)
                        addedCount += 1
                    }
                }
                if (addedCount == 0) return null
                attachSaveInfoIfApplicable(builder, extracted.fields)
                builder.build()
            }
        }
    }

    private fun planDataset(item: LockerAutofillItem, roles: List<AutofillFieldRole>): DatasetPlan? {
        val values = linkedMapOf<AutofillFieldRole, String>()
        val eligible = linkedSetOf<AutofillFieldRole>()
        for (role in roles) {
            val value = valueForRole(item, role) ?: continue
            eligible += role
            if (!item.reprompt) {
                values[role] = value
            }
        }
        if (eligible.isEmpty()) return null
        val title = item.passkey?.rpName?.takeIf { it.isNotBlank() } ?: item.title
        return DatasetPlan(
            itemId = item.id,
            title = title,
            subtitle = datasetSubtitle(item),
            requiresReprompt = item.reprompt,
            fieldValues = values,
            eligibleRoles = eligible,
            passkey = item.passkey,
        )
    }

    private fun buildDataset(
        context: Context,
        fields: List<ExtractedViewField>,
        plan: DatasetPlan,
        index: Int,
    ): Dataset? {
        val presentation = buildPresentation(context, plan.title, plan.subtitle)
        val dataset = Dataset.Builder(presentation).setId(plan.itemId)
        var boundFields = 0

        if (plan.requiresReprompt) {
            val repromptIntent = PendingIntent.getActivity(
                context,
                REQUEST_CODE_REPROMPT_BASE + index,
                Intent(context, MainActivity::class.java).apply {
                    putExtra(EXTRA_AUTOFILL_REPROMPT, true)
                    putExtra(EXTRA_AUTOFILL_ITEM_ID, plan.itemId)
                },
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
            )
            dataset.setAuthentication(repromptIntent.intentSender)
            for (field in fields) {
                if (field.role in plan.eligibleRoles) {
                    dataset.setValue(field.id, null)
                    boundFields += 1
                }
            }
        } else {
            for (field in fields) {
                val value = plan.fieldValues[field.role] ?: continue
                dataset.setValue(field.id, AutofillValue.forText(value))
                boundFields += 1
            }
        }

        return if (boundFields > 0) dataset.build() else null
    }

    private fun datasetSubtitle(item: LockerAutofillItem): String? {
        val passkey = item.passkey
        if (passkey != null) {
            val user = passkey.userName?.takeIf { it.isNotBlank() }
                ?: passkey.displayName?.takeIf { it.isNotBlank() }
                ?: item.username?.takeIf { it.isNotBlank() }
            return listOfNotNull(user, passkey.rpId, "#${passkey.signCount}").joinToString(" · ")
        }
        return item.username?.takeIf { it.isNotBlank() }
    }

    private fun valueForRole(item: LockerAutofillItem, role: AutofillFieldRole): String? =
        when (role) {
            AutofillFieldRole.USERNAME -> item.username?.takeIf { it.isNotEmpty() }
            AutofillFieldRole.EMAIL -> item.username?.takeIf { '@' in it }
            AutofillFieldRole.PASSWORD -> item.secret?.takeIf { it.isNotEmpty() }
            AutofillFieldRole.OTP -> item.otpCode?.takeIf { it.isNotEmpty() }
            AutofillFieldRole.CREDIT_CARD_NUMBER -> item.cardNumber?.takeIf { it.isNotEmpty() }
            AutofillFieldRole.CREDIT_CARD_EXPIRY -> item.cardExpiry?.takeIf { it.isNotEmpty() }
            AutofillFieldRole.CREDIT_CARD_CVV -> item.cardCvv?.takeIf { it.isNotEmpty() }
            AutofillFieldRole.PASSKEY -> item.passkey?.userName?.takeIf { it.isNotEmpty() }
                ?: item.username?.takeIf { it.isNotEmpty() }
        }

    private fun attachSaveInfoIfApplicable(
        builder: FillResponse.Builder,
        fields: List<ExtractedViewField>,
    ) {
        val passwordIds = fields.filter { it.role == AutofillFieldRole.PASSWORD }.map { it.id }
        if (passwordIds.isEmpty()) return
        val optionalIds = fields
            .filter { it.role == AutofillFieldRole.USERNAME || it.role == AutofillFieldRole.EMAIL }
            .map { it.id }
            .toTypedArray()
        val saveBuilder = SaveInfo.Builder(SaveInfo.SAVE_DATA_TYPE_PASSWORD, passwordIds.toTypedArray())
        if (optionalIds.isNotEmpty()) {
            saveBuilder.setOptionalIds(optionalIds)
        }
        builder.setSaveInfo(saveBuilder.build())
    }

    private fun buildPresentation(context: Context, title: String, subtitle: String?): RemoteViews =
        RemoteViews(context.packageName, R.layout.autofill_dataset_item).apply {
            setTextViewText(R.id.autofill_title, title)
            if (subtitle.isNullOrBlank()) {
                setViewVisibility(R.id.autofill_subtitle, View.GONE)
            } else {
                setTextViewText(R.id.autofill_subtitle, subtitle)
                setViewVisibility(R.id.autofill_subtitle, View.VISIBLE)
            }
        }

    internal companion object {
        const val EXTRA_AUTOFILL_UNLOCK = "dev.centraid.android.autofill.UNLOCK"
        const val EXTRA_AUTOFILL_REPROMPT = "dev.centraid.android.autofill.REPROMPT"
        const val EXTRA_AUTOFILL_ITEM_ID = "dev.centraid.android.autofill.ITEM_ID"
        private const val REQUEST_CODE_UNLOCK = 4201
        private const val REQUEST_CODE_REPROMPT_BASE = 4300
    }
}
