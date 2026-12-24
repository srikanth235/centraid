package org.centraid.android.session

import android.content.Context
import android.content.pm.PackageManager
import androidx.health.connect.client.aggregate.AggregationResult
import androidx.health.connect.client.aggregate.AggregationResultGroupedByPeriod
import androidx.health.connect.client.permission.HealthPermission
import androidx.health.connect.client.records.BloodGlucoseRecord
import androidx.health.connect.client.records.BloodPressureRecord
import androidx.health.connect.client.records.ExerciseSessionRecord
import androidx.health.connect.client.records.StepsRecord
import androidx.health.connect.client.records.metadata.DataOrigin
import androidx.health.connect.client.records.metadata.Device
import androidx.health.connect.client.records.metadata.Metadata
import androidx.health.connect.client.units.BloodGlucose
import androidx.health.connect.client.units.Pressure
import androidx.test.core.app.ApplicationProvider
import centraid.core.v1.ShellStoreRead
import java.time.Instant
import java.time.LocalDateTime
import java.time.ZoneId
import java.time.ZoneOffset
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class HealthFollowReaderTest {
    @Test
    fun selectedTypesAndBackgroundPermissionAreRequestedPrecisely() {
        val permissions = HealthFollowReader.permissions(
            ShellStoreRead(system = "health", chosen = listOf("steps"), ask_background = true),
        )
        assertEquals(
            setOf(
                HealthPermission.getReadPermission(StepsRecord::class),
                HealthPermission.getReadPermission(ExerciseSessionRecord::class),
                HealthPermission.PERMISSION_READ_HEALTH_DATA_IN_BACKGROUND,
            ),
            permissions,
        )
        assertTrue(HealthPermission.getReadPermission(androidx.health.connect.client.records.WeightRecord::class) !in permissions)
    }

    @Test
    fun theManifestDeclaresOnlyWhatHealthShows() {
        val permissions = HealthFollowReader.permissions(
            ShellStoreRead(
                system = "health",
                chosen = listOf(
                    "steps", "sleep_min", "active_energy_kcal", "exercise_min", "resting_hr_bpm",
                    "weight_kg", "blood_pressure", "glucose_mmol", "body_temp_c", "workouts",
                ),
                ask_background = true,
            ),
        )
        val context = ApplicationProvider.getApplicationContext<Context>()
        val declared = context.packageManager
            .getPackageInfo(context.packageName, PackageManager.GET_PERMISSIONS)
            .requestedPermissions.orEmpty()
            .filter { it.startsWith("android.permission.health.") }
            .toSet()
        assertEquals(declared - HealthPermission.PERMISSION_READ_HEALTH_DATA_HISTORY, permissions)
    }

    @Test
    fun groupedDailyTotalsUseLocalCalendarDaysAcrossDstAndMultipleSources() {
        val first = period("2026-03-08T00:00:00", 1200)
        val second = period("2026-03-09T00:00:00", 800)
        val totals = HealthFollowReader.dailyValues(listOf(first, second))
        assertEquals(mapOf("steps" to "2026-03-08" to 1200.0, "steps" to "2026-03-09" to 800.0), totals)
    }

    @Test
    fun readingsAndWorkoutsEmitStage2FieldsAndZoneOffsets() {
        val offset = ZoneOffset.ofHoursMinutes(5, 30)
        val bp = BloodPressureRecord(
            time = Instant.parse("2026-06-01T08:00:00Z"),
            zoneOffset = offset,
            metadata = Metadata.manualEntryWithId("bp-1", Device(type = Device.TYPE_UNKNOWN)),
            systolic = Pressure.millimetersOfMercury(122.0),
            diastolic = Pressure.millimetersOfMercury(78.0),
        )
        val bpFields = HealthFollowReader.bloodPressureReadingJson(bp, ZoneId.of("UTC")).getJSONObject("fields")
        assertEquals("blood_pressure", bpFields.getString("metric"))
        assertEquals(122.0, bpFields.getDouble("value"), 0.001)
        assertEquals(78.0, bpFields.getDouble("value2"), 0.001)
        assertEquals(330, bpFields.getInt("offset_min"))

        val glucose = BloodGlucoseRecord(
            time = Instant.parse("2026-06-01T07:00:00Z"),
            zoneOffset = ZoneOffset.UTC,
            metadata = Metadata.manualEntryWithId("bg-1", Device(type = Device.TYPE_UNKNOWN)),
            level = BloodGlucose.millimolesPerLiter(5.2),
            relationToMeal = BloodGlucoseRecord.RELATION_TO_MEAL_FASTING,
            specimenSource = BloodGlucoseRecord.SPECIMEN_SOURCE_CAPILLARY_BLOOD,
            mealType = 0,
        )
        val bgFields = HealthFollowReader.glucoseReadingJson(glucose, ZoneId.of("UTC")).getJSONObject("fields")
        assertEquals("fasting", bgFields.getString("context"))
        assertEquals(5.2, bgFields.getDouble("value"), 0.001)

        val workout = ExerciseSessionRecord(
            startTime = Instant.parse("2026-06-01T06:00:00Z"),
            startZoneOffset = offset,
            endTime = Instant.parse("2026-06-01T06:30:00Z"),
            endZoneOffset = offset,
            metadata = Metadata.manualEntryWithId("ex-1", Device(type = Device.TYPE_WATCH)),
            exerciseType = ExerciseSessionRecord.EXERCISE_TYPE_RUNNING,
        )
        val workoutFields = HealthFollowReader.workoutJson(
            record = workout,
            zone = ZoneId.of("UTC"),
            distanceMeters = 5_000.0,
            energyKcal = 320.5,
            heartBpm = 152.0,
            climbMeters = 45.0,
        ).getJSONObject("fields")
        assertEquals(330, workoutFields.getInt("offset_min"))
        assertEquals(5_000.0, workoutFields.getDouble("distance_m"), 0.001)
        assertEquals(320.5, workoutFields.getDouble("energy_kcal"), 0.001)
        assertEquals(152.0, workoutFields.getDouble("heart_bpm"), 0.001)
        assertEquals(45.0, workoutFields.getDouble("climb_m"), 0.001)
    }

    private fun period(start: String, steps: Long) = AggregationResultGroupedByPeriod(
        AggregationResult(
            longValues = mapOf(StepsRecord.COUNT_TOTAL.metricKey to steps),
            doubleValues = emptyMap(),
            dataOrigins = setOf(DataOrigin("wearable-a"), DataOrigin("wearable-b")),
        ),
        LocalDateTime.parse(start),
        LocalDateTime.parse(start).plusDays(1),
        false,
    )
}
