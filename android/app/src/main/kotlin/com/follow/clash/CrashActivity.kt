package com.follow.clash

import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.widget.Button
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView

/** Why the Slint UI failed last time, in its own process; the link that opened it goes on. */
class CrashActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val text = intent.getStringExtra("text").orEmpty()
        val link = intent.getStringExtra(LINK)
        val view = TextView(this).apply {
            setTextIsSelectable(true)
            textSize = 12f
            setText("SeasonCat 上次启动失败（长按可复制）：\n\n$text")
        }
        val resume = Button(this).apply {
            setText(if (link == null) "继续打开 SeasonCat" else "继续导入配置")
            setOnClickListener {
                val open = Intent(this@CrashActivity, SlintActivity::class.java)
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP)
                link?.let { open.setAction(Intent.ACTION_VIEW).setData(Uri.parse(it)) }
                startActivity(open)
                finish()
            }
        }
        val column = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(40, 120, 40, 40)
            addView(resume)
            addView(view)
        }
        setContentView(ScrollView(this).apply { addView(column) })
    }

    companion object {
        const val LINK = "link"
    }
}
