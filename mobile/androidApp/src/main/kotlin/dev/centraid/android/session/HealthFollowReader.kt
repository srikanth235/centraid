package dev.centraid.android.session

import android.content.Context
import androidx.health.connect.client.HealthConnectClient
import androidx.health.connect.client.aggregate.AggregateMetric
import androidx.health.connect.client.aggregate.AggregationResultGroupedByPeriod
import androidx.health.connect.client.changes.DeletionChange
import androidx.health.connect.client.changes.UpsertionChange
import androidx.health.connect.client.permission.HealthPermission
import androidx.health.connect.client.records.ActiveCaloriesBurnedRecord
import androidx.health.connect.client.records.BloodGlucoseRecord
import androidx.health.connect.client.records.BloodPressureRecord
import androidx.health.connect.client.records.BodyTemperatureRecord
import androidx.health.connect.client.records.DistanceRecord
import androidx.health.connect.client.records.ElevationGainedRecord
import androidx.health.connect.client.records.ExerciseSessionRecord
import androidx.health.connect.client.records.HeartRateRecord
import androidx.health.connect.client.records.Record
import androidx.health.connect.client.records.RestingHeartRateRecord
import androidx.health.connect.client.records.SleepSessionRecord
import androidx.health.connect.client.records.StepsRecord
import androidx.health.connect.client.records.WeightRecord
import androidx.health.connect.client.request.AggregateGroupByPeriodRequest
import androidx.health.connect.client.request.AggregateRequest
import androidx.health.connect.client.request.ChangesTokenRequest
import androidx.health.connect.client.request.ReadRecordsRequest
import androidx.health.connect.client.time.TimeRangeFilter
import centraid.core.v1.FollowGrant
import centraid.core.v1.ShellStoreRead
import dev.centraid.design.KitWords
import java.time.Duration
import java.time.Instant
import java.time.Period
import java.time.ZoneId
import java.time.ZoneOffset
import java.time.format.DateTimeFormatter
import kotlin.reflect.KClass
import org.json.JSONArray
import org.json.JSONObject

/** Read-only Health Connect adapter. Every snapshot is incomplete because the phone cannot prove
 * that every selected record type is readable; denied types are carried to core explicitly. */
internal object HealthFollowReader {
    private const val HEALTH_CONNECT_PROVIDER = "com.google.android.apps.healthdata"
    const val FRAMEWORK_REQUEST_PERMISSIONS = "android.health.connect.action.REQUEST_HEALTH_PERMISSIONS"

    private val metricRecordTypes: Map<String, KClass<out Record>> = linkedMapOf(
        "workouts" to ExerciseSessionRecord::class,
        "steps" to StepsRecord::class,
        "active_energy_kcal" to ActiveCaloriesBurnedRecord::class,
        "exercise_min" to ExerciseSessionRecord::class,
        "sleep_min" to SleepSessionRecord::class,
        "resting_hr_bpm" to RestingHeartRateRecord::class,
        "weight_kg" to WeightRecord::class,
        "blood_pressure" to BloodPressureRecord::class,
        "glucose_mmol" to BloodGlucoseRecord::class,
        "body_temp_c" to BodyTemperatureRecord::class,
    )

    data class Result(val grant: FollowGrant, val inputJson: String)

    fun available(context: Context): Boolean =
        HealthConnectClient.getSdkStatus(context, HEALTH_CONNECT_PROVIDER) == HealthConnectClient.SDK_AVAILABLE &&
            permissionScreenExists(context)

    internal fun permissionScreenExists(context: Context, sdk: Int = android.os.Build.VERSION.SDK_INT): Boolean {
        val intent = if (sdk >= 34) {
            android.content.Intent(FRAMEWORK_REQUEST_PERMISSIONS)
        } else {
            androidx.health.connect.client.PermissionController.createRequestPermissionResultContract()
                .createIntent(context, setOf(HealthPermission.PERMISSION_READ_HEALTH_DATA_IN_BACKGROUND))
        }
        return intent.resolveActivity(context.packageManager) != null
    }

    suspend fun ask(permissions: Set<String>, request: suspend (Set<String>) -> Set<String>): Set<String>? =
        try {
            request(permissions)
        } catch (_: android.content.ActivityNotFoundException) {
            null
        }

    suspend fun granted(context: Context): Set<String>? {
        if (!available(context)) return null
        return runCatching { HealthConnectClient.getOrCreate(context, HEALTH_CONNECT_PROVIDER).permissionController.getGrantedPermissions() }
            .getOrNull()
    }

    fun permissions(read: ShellStoreRead): Set<String> {
        val chosen = read.chosen.toSet()
        val types = linkedSetOf<String>()
        types += HealthPermission.getReadPermission(ExerciseSessionRecord::class)
        for (metric in chosen) {
            metricRecordTypes[metric]?.let { types += HealthPermission.getReadPermission(it) }
        }
        if ("workouts" in chosen) {
            types += HealthPermission.getReadPermission(DistanceRecord::class)
            types += HealthPermission.getReadPermission(ActiveCaloriesBurnedRecord::class)
            types += HealthPermission.getReadPermission(HeartRateRecord::class)
            types += HealthPermission.getReadPermission(ElevationGainedRecord::class)
        }
        if (read.ask_background) types += HealthPermission.PERMISSION_READ_HEALTH_DATA_IN_BACKGROUND
        return types
    }

    fun refusedTypes(read: ShellStoreRead, granted: Set<String>): List<String> {
        val chosen = read.chosen.toSet()
        return metricRecordTypes.filter { (name, recordClass) ->
            (name == "workouts" || name in chosen) && HealthPermission.getReadPermission(recordClass) !in granted
        }.keys.toList()
    }

    fun backgroundRefused(read: ShellStoreRead, granted: Set<String>): Boolean =
        read.ask_background && HealthPermission.PERMISSION_READ_HEALTH_DATA_IN_BACKGROUND !in granted

    suspend fun read(context: Context, read: ShellStoreRead, granted: Set<String>): Result {
        if (!available(context)) {
            return Result(FollowGrant.FOLLOW_GRANT_UNAVAILABLE, "")
        }
        val requested = permissions(read)
        val refused = requested - granted
        val contentPermissions = requested - HealthPermission.PERMISSION_READ_HEALTH_DATA_IN_BACKGROUND
        if (granted.intersect(contentPermissions).isEmpty()) {
            return Result(FollowGrant.FOLLOW_GRANT_REFUSED, "")
        }
        val client = HealthConnectClient.getOrCreate(context, HEALTH_CONNECT_PROVIDER)
        val now = Instant.now()
        val from = now.minus(Duration.ofDays(read.days_back.toLong().coerceAtLeast(1)))
        val workoutFrom = if (read.workouts_since_ms > 0) Instant.ofEpochMilli(read.workouts_since_ms) else now.minus(Duration.ofDays(90))
        val zone = ZoneId.systemDefault()
        val chosen = read.chosen.toSet()
        val workouts = JSONArray()
        val gone = JSONArray()
        val readings = JSONArray()
        val recordTypes = recordTypes(chosen, granted)
        val nextCursor: String
        val deltaRecords: List<Record>
        if (read.cursor.isNotEmpty()) {
            val delta = changes(client, read.cursor)
            if (delta.expired) {
                nextCursor = client.getChangesToken(ChangesTokenRequest(recordTypes = recordTypes))
                deltaRecords = if (hasPerm(granted, ExerciseSessionRecord::class)) {
                    readAll<ExerciseSessionRecord>(client, workoutFrom, now)
                } else emptyList()
            } else {
                nextCursor = delta.token
                deltaRecords = delta.upserts
                delta.deleted.forEach(gone::put)
            }
        } else {
            nextCursor = client.getChangesToken(ChangesTokenRequest(recordTypes = recordTypes))
            deltaRecords = if (hasPerm(granted, ExerciseSessionRecord::class)) {
                readAll<ExerciseSessionRecord>(client, workoutFrom, now)
            } else emptyList()
        }
        if (hasPerm(granted, ExerciseSessionRecord::class)) {
            val workoutAggMetrics = workoutAggregateMetrics(granted)
            deltaRecords.filterIsInstance<ExerciseSessionRecord>()
                .filter { !it.startTime.isBefore(workoutFrom) && !it.startTime.isAfter(now) }
                .forEach { record ->
                    val stats = if (workoutAggMetrics.isNotEmpty() && record.endTime.isAfter(record.startTime)) {
                        runCatching {
                            client.aggregate(
                                AggregateRequest(
                                    metrics = workoutAggMetrics,
                                    timeRangeFilter = TimeRangeFilter.between(record.startTime, record.endTime),
                                ),
                            )
                        }.getOrNull()
                    } else null
                    workouts.put(
                        workoutJson(
                            record = record,
                            zone = zone,
                            distanceMeters = stats?.get(DistanceRecord.DISTANCE_TOTAL)?.inMeters,
                            energyKcal = stats?.get(ActiveCaloriesBurnedRecord.ACTIVE_CALORIES_TOTAL)?.inKilocalories,
                            heartBpm = stats?.get(HeartRateRecord.BPM_AVG)?.toDouble(),
                            climbMeters = stats?.get(ElevationGainedRecord.ELEVATION_GAINED_TOTAL)?.inMeters,
                        ),
                    )
                }
        }

        val daily = dailyTotals(client, chosen, granted, from, now, zone)

        collectReadings(client, chosen, granted, from, now, zone, readings)

        val days = JSONArray()
        daily.forEach { (key, value) ->
            days.put(JSONObject().put("day", key.second).put("metric", key.first).put("value", value))
        }

        val originWorkouts = JSONObject().put("ref", "health-connect:workouts").put("label", KitWords.HEALTH_CONNECT_RATIONALE_TITLE)
        if (read.cursor.isNotEmpty()) originWorkouts.put("cursor", read.cursor)
        val input = JSONObject()
            .put("workouts", JSONObject()
                .put("origin", originWorkouts.put("cursor", nextCursor))
                .put("records", workouts)
                .put("complete", false)
                .put("gone", gone))
            .put("readings", JSONObject()
                .put("origin", JSONObject().put("ref", "health-connect:readings").put("label", KitWords.HEALTH_CONNECT_RATIONALE_TITLE))
                .put("records", readings)
                .put("complete", false))
            .put("totals", JSONObject()
                .put("origin", JSONObject().put("system", "health").put("ref", "health-connect:totals"))
                .put("days", days))
        val grant = if (refused.isEmpty()) FollowGrant.FOLLOW_GRANT_GRANTED else FollowGrant.FOLLOW_GRANT_LIMITED
        return Result(grant, input.toString())
    }

    private suspend fun collectReadings(
        client: HealthConnectClient,
        chosen: Set<String>,
        granted: Set<String>,
        from: Instant,
        now: Instant,
        zone: ZoneId,
        readings: JSONArray,
    ) {
        if ("weight_kg" in chosen && hasPerm(granted, WeightRecord::class)) {
            readAll<WeightRecord>(client, from, now).forEach { r ->
                readings.put(readingJson(r.metadata.id, "weight_kg", r.time, r.zoneOffset, zone, r.weight.inKilograms))
            }
        }
        if ("blood_pressure" in chosen && hasPerm(granted, BloodPressureRecord::class)) {
            readAll<BloodPressureRecord>(client, from, now).forEach { r ->
                readings.put(bloodPressureReadingJson(r, zone))
            }
        }
        if ("glucose_mmol" in chosen && hasPerm(granted, BloodGlucoseRecord::class)) {
            readAll<BloodGlucoseRecord>(client, from, now).forEach { r ->
                readings.put(glucoseReadingJson(r, zone))
            }
        }
        if ("body_temp_c" in chosen && hasPerm(granted, BodyTemperatureRecord::class)) {
            readAll<BodyTemperatureRecord>(client, from, now).forEach { r ->
                readings.put(readingJson(r.metadata.id, "body_temp_c", r.time, r.zoneOffset, zone, r.temperature.inCelsius))
            }
        }
    }

    internal fun workoutJson(
        record: ExerciseSessionRecord,
        zone: ZoneId,
        distanceMeters: Double? = null,
        energyKcal: Double? = null,
        heartBpm: Double? = null,
        climbMeters: Double? = null,
    ): JSONObject {
        val type = ExerciseSessionRecord.EXERCISE_TYPE_INT_TO_STRING_MAP[record.exerciseType]
            ?: "workout-${record.exerciseType}"
        val fields = JSONObject()
            .put("kind", type)
            .put("starts", record.startTime.toString())
            .put("ends", record.endTime.toString())
            .put("recorded_by", record.metadata.dataOrigin.packageName)
            .put("moving_s", Duration.between(record.startTime, record.endTime).toMillis() / 1000.0)
        offsetMinutes(record.startZoneOffset, record.startTime, zone)?.let { fields.put("offset_min", it) }
        distanceMeters?.takeIf { it.isFinite() && it >= 0.0 }?.let { fields.put("distance_m", it) }
        energyKcal?.takeIf { it.isFinite() && it >= 0.0 }?.let { fields.put("energy_kcal", it) }
        heartBpm?.takeIf { it.isFinite() && it > 0.0 }?.let { fields.put("heart_bpm", it) }
        climbMeters?.takeIf { it.isFinite() && it >= 0.0 }?.let { fields.put("climb_m", it) }
        return JSONObject().put("external_id", record.metadata.id).put("fields", fields)
    }

    internal fun bloodPressureReadingJson(record: BloodPressureRecord, zone: ZoneId): JSONObject =
        readingJson(
            id = record.metadata.id,
            metric = "blood_pressure",
            at = record.time,
            zoneOffset = record.zoneOffset,
            fallbackZone = zone,
            value = record.systolic.inMillimetersOfMercury,
            value2 = record.diastolic.inMillimetersOfMercury,
        )

    internal fun glucoseReadingJson(record: BloodGlucoseRecord, zone: ZoneId): JSONObject {
        val context = when (record.relationToMeal) {
            BloodGlucoseRecord.RELATION_TO_MEAL_FASTING -> "fasting"
            BloodGlucoseRecord.RELATION_TO_MEAL_BEFORE_MEAL -> "before meal"
            BloodGlucoseRecord.RELATION_TO_MEAL_AFTER_MEAL -> "after meal"
            else -> null
        }
        return readingJson(
            id = record.metadata.id,
            metric = "glucose_mmol",
            at = record.time,
            zoneOffset = record.zoneOffset,
            fallbackZone = zone,
            value = record.level.inMillimolesPerLiter,
            context = context,
        )
    }

    internal fun readingJson(
        id: String,
        metric: String,
        at: Instant,
        zoneOffset: ZoneOffset?,
        fallbackZone: ZoneId,
        value: Double,
        value2: Double? = null,
        context: String? = null,
    ): JSONObject {
        val fields = JSONObject()
            .put("metric", metric)
            .put("at", at.toString())
            .put("value", value)
        value2?.let { fields.put("value2", it) }
        context?.takeIf { it.isNotBlank() }?.let { fields.put("context", it) }
        offsetMinutes(zoneOffset, at, fallbackZone)?.let { fields.put("offset_min", it) }
        return JSONObject().put("external_id", id).put("fields", fields)
    }

    private fun workoutAggregateMetrics(granted: Set<String>): Set<AggregateMetric<*>> = buildSet {
        if (hasPerm(granted, DistanceRecord::class)) add(DistanceRecord.DISTANCE_TOTAL)
        if (hasPerm(granted, ActiveCaloriesBurnedRecord::class)) add(ActiveCaloriesBurnedRecord.ACTIVE_CALORIES_TOTAL)
        if (hasPerm(granted, HeartRateRecord::class)) add(HeartRateRecord.BPM_AVG)
        if (hasPerm(granted, ElevationGainedRecord::class)) add(ElevationGainedRecord.ELEVATION_GAINED_TOTAL)
    }

    private suspend inline fun <reified T : Record> readAll(
        client: HealthConnectClient,
        start: Instant,
        end: Instant,
    ): List<T> {
        val records = mutableListOf<T>()
        var token: String? = null
        do {
            val page = client.readRecords(
                ReadRecordsRequest(
                    recordType = T::class,
                    timeRangeFilter = TimeRangeFilter.between(start, end),
                    pageSize = 1_000,
                    pageToken = token,
                ),
            )
            records += page.records
            token = page.pageToken
        } while (token != null)
        return records
    }

    private suspend fun dailyTotals(
        client: HealthConnectClient,
        chosen: Set<String>,
        granted: Set<String>,
        start: Instant,
        end: Instant,
        zone: ZoneId,
    ): Map<Pair<String, String>, Double> {
        val metrics = linkedSetOf<AggregateMetric<*>>()
        if ("steps" in chosen && hasPerm(granted, StepsRecord::class)) metrics += StepsRecord.COUNT_TOTAL
        if ("active_energy_kcal" in chosen && hasPerm(granted, ActiveCaloriesBurnedRecord::class)) metrics += ActiveCaloriesBurnedRecord.ACTIVE_CALORIES_TOTAL
        if ("exercise_min" in chosen && hasPerm(granted, ExerciseSessionRecord::class)) metrics += ExerciseSessionRecord.EXERCISE_DURATION_TOTAL
        if ("sleep_min" in chosen && hasPerm(granted, SleepSessionRecord::class)) metrics += SleepSessionRecord.SLEEP_DURATION_TOTAL
        if ("resting_hr_bpm" in chosen && hasPerm(granted, RestingHeartRateRecord::class)) metrics += RestingHeartRateRecord.BPM_AVG
        if (metrics.isEmpty()) return emptyMap()
        val localStart = start.atZone(zone).toLocalDate().atStartOfDay()
        val localEnd = end.atZone(zone).toLocalDateTime()
        val groups = client.aggregateGroupByPeriod(
            AggregateGroupByPeriodRequest(
                metrics = metrics,
                timeRangeFilter = TimeRangeFilter.between(localStart, localEnd),
                timeRangeSlicer = Period.ofDays(1),
            ),
        )
        return dailyValues(groups)
    }

    private data class Delta(val token: String, val upserts: List<Record>, val deleted: List<String>, val expired: Boolean)

    private suspend fun changes(client: HealthConnectClient, cursor: String): Delta {
        var token = cursor
        val upserts = mutableListOf<Record>()
        val deleted = mutableListOf<String>()
        while (true) {
            val response = client.getChanges(token)
            if (response.changesTokenExpired) return Delta("", emptyList(), emptyList(), expired = true)
            response.changes.forEach { change ->
                when (change) {
                    is UpsertionChange -> upserts += change.record
                    is DeletionChange -> deleted += change.recordId
                }
            }
            token = response.nextChangesToken
            if (!response.hasMore) break
        }
        return Delta(token, upserts, deleted, expired = false)
    }

    private fun recordTypes(chosen: Set<String>, granted: Set<String>): Set<KClass<out Record>> = buildSet {
        if (hasPerm(granted, ExerciseSessionRecord::class)) add(ExerciseSessionRecord::class)
        for (metric in chosen) {
            val type = metricRecordTypes[metric] ?: continue
            if (hasPerm(granted, type)) add(type)
        }
        if ("workouts" in chosen && hasPerm(granted, ElevationGainedRecord::class)) {
            add(ElevationGainedRecord::class)
        }
    }

    internal fun dailyValues(groups: List<AggregationResultGroupedByPeriod>): Map<Pair<String, String>, Double> {
        val totals = linkedMapOf<Pair<String, String>, Double>()
        for (group in groups) {
            val day = group.startTime.toLocalDate().format(DateTimeFormatter.ISO_LOCAL_DATE)
            group.result[StepsRecord.COUNT_TOTAL]?.let { totals["steps" to day] = it.toDouble() }
            group.result[ActiveCaloriesBurnedRecord.ACTIVE_CALORIES_TOTAL]?.let {
                totals["active_energy_kcal" to day] = it.inKilocalories
            }
            group.result[ExerciseSessionRecord.EXERCISE_DURATION_TOTAL]?.let {
                totals["exercise_min" to day] = it.toMillis() / 60_000.0
            }
            group.result[SleepSessionRecord.SLEEP_DURATION_TOTAL]?.let {
                totals["sleep_min" to day] = it.toMillis() / 60_000.0
            }
            group.result[RestingHeartRateRecord.BPM_AVG]?.let {
                totals["resting_hr_bpm" to day] = it.toDouble()
            }
        }
        return totals
    }

    private fun hasPerm(granted: Set<String>, recordClass: KClass<out Record>): Boolean =
        HealthPermission.getReadPermission(recordClass) in granted

    internal fun offsetMinutes(zoneOffset: ZoneOffset?, at: Instant, fallbackZone: ZoneId): Int? {
        val minutes = (zoneOffset ?: fallbackZone.rules.getOffset(at)).totalSeconds / 60
        return minutes.takeIf { it in -1080..1080 }
    }
}
