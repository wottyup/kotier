package com.easytier.service

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import com.easytier.MainActivity
import com.easytier.R

/** Keeps the in-process networking core active when its activity is in the background. */
class NetworkForegroundService : Service() {
    companion object {
        private const val CHANNEL_ID = "kotier_network"
        private const val NOTIFICATION_ID = 1001
        private val instances = mutableSetOf<String>()

        @Synchronized
        fun acquire(context: Context, instanceName: String): Boolean {
            val added = instances.add(instanceName)
            try {
                context.startForegroundService(Intent(context, NetworkForegroundService::class.java))
            } catch (error: Exception) {
                if (added) instances.remove(instanceName)
                throw error
            }
            return added
        }

        @Synchronized
        fun release(context: Context, instanceName: String) {
            instances.remove(instanceName)
            if (instances.isEmpty()) {
                context.stopService(Intent(context, NetworkForegroundService::class.java))
            }
        }

        @Synchronized
        fun releaseAll(context: Context) {
            instances.clear()
            context.stopService(Intent(context, NetworkForegroundService::class.java))
        }

        @Synchronized
        private fun hasInstances(): Boolean = instances.isNotEmpty()
    }

    override fun onCreate() {
        super.onCreate()
        getSystemService(NotificationManager::class.java).createNotificationChannel(
            NotificationChannel(CHANNEL_ID, "内网连接", NotificationManager.IMPORTANCE_LOW)
        )
        val openApp = PendingIntent.getActivity(
            this, 0, Intent(this, MainActivity::class.java),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        val notification = Notification.Builder(this, CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_nav_network)
            .setContentTitle("Kotier 正在运行")
            .setContentText("内网组网正在后台运行，点击打开 Kotier")
            .setContentIntent(openApp)
            .setCategory(Notification.CATEGORY_SERVICE)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setShowWhen(false)
            .build()
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            startForeground(NOTIFICATION_ID, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
        } else {
            startForeground(NOTIFICATION_ID, notification)
        }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (!hasInstances()) stopSelf(startId)
        // Native instances do not survive process death. Do not show a running
        // notification after the system restarts an otherwise empty process.
        return START_NOT_STICKY
    }

    override fun onBind(intent: Intent?): IBinder? = null
}
