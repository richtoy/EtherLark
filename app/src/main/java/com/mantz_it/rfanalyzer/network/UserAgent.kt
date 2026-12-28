package com.mantz_it.rfanalyzer.network

import com.mantz_it.rfanalyzer.BuildConfig

/**
 * The name under which the app contacts public services (EiBi, POTA, SOTA, KiwiSDR, station lists).
 * Etherlark's own, so that its operators can tell it from RF Analyzer and other forks. Every request
 * to such a service must carry it: without one, Android sends its own default ("Dalvik/...").
 */
val USER_AGENT = "Etherlark/${BuildConfig.VERSION_NAME}"
