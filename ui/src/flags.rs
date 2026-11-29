//! Round flags of the ISO 3166-1 countries (HatScripts/circle-flags, MIT, kept in `ui/flags/`)
//! drawn off the UI thread and kept once drawn, and each country's Chinese name from CLDR's
//! zh territory names, the short form where CLDR has one.

use crate::app_icons::Pixels;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

/// Large enough for the status card's flag at 3x density.
pub const SIDE: u32 = 96;

const FLAGS: &[(&str, &str)] = &[
    ("ad", include_str!("../flags/ad.svg")),
    ("ae", include_str!("../flags/ae.svg")),
    ("af", include_str!("../flags/af.svg")),
    ("ag", include_str!("../flags/ag.svg")),
    ("ai", include_str!("../flags/ai.svg")),
    ("al", include_str!("../flags/al.svg")),
    ("am", include_str!("../flags/am.svg")),
    ("ao", include_str!("../flags/ao.svg")),
    ("aq", include_str!("../flags/aq.svg")),
    ("ar", include_str!("../flags/ar.svg")),
    ("as", include_str!("../flags/as.svg")),
    ("at", include_str!("../flags/at.svg")),
    ("au", include_str!("../flags/au.svg")),
    ("aw", include_str!("../flags/aw.svg")),
    ("ax", include_str!("../flags/ax.svg")),
    ("az", include_str!("../flags/az.svg")),
    ("ba", include_str!("../flags/ba.svg")),
    ("bb", include_str!("../flags/bb.svg")),
    ("bd", include_str!("../flags/bd.svg")),
    ("be", include_str!("../flags/be.svg")),
    ("bf", include_str!("../flags/bf.svg")),
    ("bg", include_str!("../flags/bg.svg")),
    ("bh", include_str!("../flags/bh.svg")),
    ("bi", include_str!("../flags/bi.svg")),
    ("bj", include_str!("../flags/bj.svg")),
    ("bl", include_str!("../flags/bl.svg")),
    ("bm", include_str!("../flags/bm.svg")),
    ("bn", include_str!("../flags/bn.svg")),
    ("bo", include_str!("../flags/bo.svg")),
    ("bq", include_str!("../flags/bq.svg")),
    ("br", include_str!("../flags/br.svg")),
    ("bs", include_str!("../flags/bs.svg")),
    ("bt", include_str!("../flags/bt.svg")),
    ("bw", include_str!("../flags/bw.svg")),
    ("by", include_str!("../flags/by.svg")),
    ("bz", include_str!("../flags/bz.svg")),
    ("ca", include_str!("../flags/ca.svg")),
    ("cc", include_str!("../flags/cc.svg")),
    ("cd", include_str!("../flags/cd.svg")),
    ("cf", include_str!("../flags/cf.svg")),
    ("cg", include_str!("../flags/cg.svg")),
    ("ch", include_str!("../flags/ch.svg")),
    ("ci", include_str!("../flags/ci.svg")),
    ("ck", include_str!("../flags/ck.svg")),
    ("cl", include_str!("../flags/cl.svg")),
    ("cm", include_str!("../flags/cm.svg")),
    ("cn", include_str!("../flags/cn.svg")),
    ("co", include_str!("../flags/co.svg")),
    ("cr", include_str!("../flags/cr.svg")),
    ("cu", include_str!("../flags/cu.svg")),
    ("cv", include_str!("../flags/cv.svg")),
    ("cw", include_str!("../flags/cw.svg")),
    ("cx", include_str!("../flags/cx.svg")),
    ("cy", include_str!("../flags/cy.svg")),
    ("cz", include_str!("../flags/cz.svg")),
    ("de", include_str!("../flags/de.svg")),
    ("dj", include_str!("../flags/dj.svg")),
    ("dk", include_str!("../flags/dk.svg")),
    ("dm", include_str!("../flags/dm.svg")),
    ("do", include_str!("../flags/do.svg")),
    ("dz", include_str!("../flags/dz.svg")),
    ("ec", include_str!("../flags/ec.svg")),
    ("ee", include_str!("../flags/ee.svg")),
    ("eg", include_str!("../flags/eg.svg")),
    ("eh", include_str!("../flags/eh.svg")),
    ("er", include_str!("../flags/er.svg")),
    ("es", include_str!("../flags/es.svg")),
    ("et", include_str!("../flags/et.svg")),
    ("fi", include_str!("../flags/fi.svg")),
    ("fj", include_str!("../flags/fj.svg")),
    ("fk", include_str!("../flags/fk.svg")),
    ("fm", include_str!("../flags/fm.svg")),
    ("fo", include_str!("../flags/fo.svg")),
    ("fr", include_str!("../flags/fr.svg")),
    ("ga", include_str!("../flags/ga.svg")),
    ("gb", include_str!("../flags/gb.svg")),
    ("gd", include_str!("../flags/gd.svg")),
    ("ge", include_str!("../flags/ge.svg")),
    ("gf", include_str!("../flags/gf.svg")),
    ("gg", include_str!("../flags/gg.svg")),
    ("gh", include_str!("../flags/gh.svg")),
    ("gi", include_str!("../flags/gi.svg")),
    ("gl", include_str!("../flags/gl.svg")),
    ("gm", include_str!("../flags/gm.svg")),
    ("gn", include_str!("../flags/gn.svg")),
    ("gp", include_str!("../flags/gp.svg")),
    ("gq", include_str!("../flags/gq.svg")),
    ("gr", include_str!("../flags/gr.svg")),
    ("gs", include_str!("../flags/gs.svg")),
    ("gt", include_str!("../flags/gt.svg")),
    ("gu", include_str!("../flags/gu.svg")),
    ("gw", include_str!("../flags/gw.svg")),
    ("gy", include_str!("../flags/gy.svg")),
    ("hk", include_str!("../flags/hk.svg")),
    ("hn", include_str!("../flags/hn.svg")),
    ("hr", include_str!("../flags/hr.svg")),
    ("ht", include_str!("../flags/ht.svg")),
    ("hu", include_str!("../flags/hu.svg")),
    ("id", include_str!("../flags/id.svg")),
    ("ie", include_str!("../flags/ie.svg")),
    ("il", include_str!("../flags/il.svg")),
    ("im", include_str!("../flags/im.svg")),
    ("in", include_str!("../flags/in.svg")),
    ("io", include_str!("../flags/io.svg")),
    ("iq", include_str!("../flags/iq.svg")),
    ("ir", include_str!("../flags/ir.svg")),
    ("is", include_str!("../flags/is.svg")),
    ("it", include_str!("../flags/it.svg")),
    ("je", include_str!("../flags/je.svg")),
    ("jm", include_str!("../flags/jm.svg")),
    ("jo", include_str!("../flags/jo.svg")),
    ("jp", include_str!("../flags/jp.svg")),
    ("ke", include_str!("../flags/ke.svg")),
    ("kg", include_str!("../flags/kg.svg")),
    ("kh", include_str!("../flags/kh.svg")),
    ("ki", include_str!("../flags/ki.svg")),
    ("km", include_str!("../flags/km.svg")),
    ("kn", include_str!("../flags/kn.svg")),
    ("kp", include_str!("../flags/kp.svg")),
    ("kr", include_str!("../flags/kr.svg")),
    ("kw", include_str!("../flags/kw.svg")),
    ("ky", include_str!("../flags/ky.svg")),
    ("kz", include_str!("../flags/kz.svg")),
    ("la", include_str!("../flags/la.svg")),
    ("lb", include_str!("../flags/lb.svg")),
    ("lc", include_str!("../flags/lc.svg")),
    ("li", include_str!("../flags/li.svg")),
    ("lk", include_str!("../flags/lk.svg")),
    ("lr", include_str!("../flags/lr.svg")),
    ("ls", include_str!("../flags/ls.svg")),
    ("lt", include_str!("../flags/lt.svg")),
    ("lu", include_str!("../flags/lu.svg")),
    ("lv", include_str!("../flags/lv.svg")),
    ("ly", include_str!("../flags/ly.svg")),
    ("ma", include_str!("../flags/ma.svg")),
    ("mc", include_str!("../flags/mc.svg")),
    ("md", include_str!("../flags/md.svg")),
    ("me", include_str!("../flags/me.svg")),
    ("mf", include_str!("../flags/mf.svg")),
    ("mg", include_str!("../flags/mg.svg")),
    ("mh", include_str!("../flags/mh.svg")),
    ("mk", include_str!("../flags/mk.svg")),
    ("ml", include_str!("../flags/ml.svg")),
    ("mm", include_str!("../flags/mm.svg")),
    ("mn", include_str!("../flags/mn.svg")),
    ("mo", include_str!("../flags/mo.svg")),
    ("mp", include_str!("../flags/mp.svg")),
    ("mq", include_str!("../flags/mq.svg")),
    ("mr", include_str!("../flags/mr.svg")),
    ("ms", include_str!("../flags/ms.svg")),
    ("mt", include_str!("../flags/mt.svg")),
    ("mu", include_str!("../flags/mu.svg")),
    ("mv", include_str!("../flags/mv.svg")),
    ("mw", include_str!("../flags/mw.svg")),
    ("mx", include_str!("../flags/mx.svg")),
    ("my", include_str!("../flags/my.svg")),
    ("mz", include_str!("../flags/mz.svg")),
    ("na", include_str!("../flags/na.svg")),
    ("nc", include_str!("../flags/nc.svg")),
    ("ne", include_str!("../flags/ne.svg")),
    ("nf", include_str!("../flags/nf.svg")),
    ("ng", include_str!("../flags/ng.svg")),
    ("ni", include_str!("../flags/ni.svg")),
    ("nl", include_str!("../flags/nl.svg")),
    ("no", include_str!("../flags/no.svg")),
    ("np", include_str!("../flags/np.svg")),
    ("nr", include_str!("../flags/nr.svg")),
    ("nu", include_str!("../flags/nu.svg")),
    ("nz", include_str!("../flags/nz.svg")),
    ("om", include_str!("../flags/om.svg")),
    ("pa", include_str!("../flags/pa.svg")),
    ("pe", include_str!("../flags/pe.svg")),
    ("pf", include_str!("../flags/pf.svg")),
    ("pg", include_str!("../flags/pg.svg")),
    ("ph", include_str!("../flags/ph.svg")),
    ("pk", include_str!("../flags/pk.svg")),
    ("pl", include_str!("../flags/pl.svg")),
    ("pm", include_str!("../flags/pm.svg")),
    ("pn", include_str!("../flags/pn.svg")),
    ("pr", include_str!("../flags/pr.svg")),
    ("ps", include_str!("../flags/ps.svg")),
    ("pt", include_str!("../flags/pt.svg")),
    ("pw", include_str!("../flags/pw.svg")),
    ("py", include_str!("../flags/py.svg")),
    ("qa", include_str!("../flags/qa.svg")),
    ("re", include_str!("../flags/re.svg")),
    ("ro", include_str!("../flags/ro.svg")),
    ("rs", include_str!("../flags/rs.svg")),
    ("ru", include_str!("../flags/ru.svg")),
    ("rw", include_str!("../flags/rw.svg")),
    ("sa", include_str!("../flags/sa.svg")),
    ("sb", include_str!("../flags/sb.svg")),
    ("sc", include_str!("../flags/sc.svg")),
    ("sd", include_str!("../flags/sd.svg")),
    ("se", include_str!("../flags/se.svg")),
    ("sg", include_str!("../flags/sg.svg")),
    ("sh", include_str!("../flags/sh.svg")),
    ("si", include_str!("../flags/si.svg")),
    ("sk", include_str!("../flags/sk.svg")),
    ("sl", include_str!("../flags/sl.svg")),
    ("sm", include_str!("../flags/sm.svg")),
    ("sn", include_str!("../flags/sn.svg")),
    ("so", include_str!("../flags/so.svg")),
    ("sr", include_str!("../flags/sr.svg")),
    ("ss", include_str!("../flags/ss.svg")),
    ("st", include_str!("../flags/st.svg")),
    ("sv", include_str!("../flags/sv.svg")),
    ("sx", include_str!("../flags/sx.svg")),
    ("sy", include_str!("../flags/sy.svg")),
    ("sz", include_str!("../flags/sz.svg")),
    ("tc", include_str!("../flags/tc.svg")),
    ("td", include_str!("../flags/td.svg")),
    ("tf", include_str!("../flags/tf.svg")),
    ("tg", include_str!("../flags/tg.svg")),
    ("th", include_str!("../flags/th.svg")),
    ("tj", include_str!("../flags/tj.svg")),
    ("tk", include_str!("../flags/tk.svg")),
    ("tl", include_str!("../flags/tl.svg")),
    ("tm", include_str!("../flags/tm.svg")),
    ("tn", include_str!("../flags/tn.svg")),
    ("to", include_str!("../flags/to.svg")),
    ("tr", include_str!("../flags/tr.svg")),
    ("tt", include_str!("../flags/tt.svg")),
    ("tv", include_str!("../flags/tv.svg")),
    ("tw", include_str!("../flags/tw.svg")),
    ("tz", include_str!("../flags/tz.svg")),
    ("ua", include_str!("../flags/ua.svg")),
    ("ug", include_str!("../flags/ug.svg")),
    ("us", include_str!("../flags/us.svg")),
    ("uy", include_str!("../flags/uy.svg")),
    ("uz", include_str!("../flags/uz.svg")),
    ("va", include_str!("../flags/va.svg")),
    ("vc", include_str!("../flags/vc.svg")),
    ("ve", include_str!("../flags/ve.svg")),
    ("vg", include_str!("../flags/vg.svg")),
    ("vi", include_str!("../flags/vi.svg")),
    ("vn", include_str!("../flags/vn.svg")),
    ("vu", include_str!("../flags/vu.svg")),
    ("wf", include_str!("../flags/wf.svg")),
    ("ws", include_str!("../flags/ws.svg")),
    ("ye", include_str!("../flags/ye.svg")),
    ("yt", include_str!("../flags/yt.svg")),
    ("za", include_str!("../flags/za.svg")),
    ("zm", include_str!("../flags/zm.svg")),
    ("zw", include_str!("../flags/zw.svg")),
];

/// Codes whose flag is another country's, drawn from that one.
const SAME_FLAG: &[(&str, &str)] = &[("bv", "no"), ("hm", "au"), ("sj", "no"), ("um", "us")];

const NAMES: &[(&str, &str)] = &[
    ("ad", "安道尔"),
    ("ae", "阿拉伯联合酋长国"),
    ("af", "阿富汗"),
    ("ag", "安提瓜和巴布达"),
    ("ai", "安圭拉"),
    ("al", "阿尔巴尼亚"),
    ("am", "亚美尼亚"),
    ("ao", "安哥拉"),
    ("aq", "南极洲"),
    ("ar", "阿根廷"),
    ("as", "美属萨摩亚"),
    ("at", "奥地利"),
    ("au", "澳大利亚"),
    ("aw", "阿鲁巴"),
    ("ax", "奥兰群岛"),
    ("az", "阿塞拜疆"),
    ("ba", "波斯尼亚和黑塞哥维那"),
    ("bb", "巴巴多斯"),
    ("bd", "孟加拉国"),
    ("be", "比利时"),
    ("bf", "布基纳法索"),
    ("bg", "保加利亚"),
    ("bh", "巴林"),
    ("bi", "布隆迪"),
    ("bj", "贝宁"),
    ("bl", "圣巴泰勒米"),
    ("bm", "百慕大"),
    ("bn", "文莱"),
    ("bo", "玻利维亚"),
    ("bq", "荷属加勒比区"),
    ("br", "巴西"),
    ("bs", "巴哈马"),
    ("bt", "不丹"),
    ("bv", "布韦岛"),
    ("bw", "博茨瓦纳"),
    ("by", "白俄罗斯"),
    ("bz", "伯利兹"),
    ("ca", "加拿大"),
    ("cc", "科科斯（基林）群岛"),
    ("cd", "刚果（金）"),
    ("cf", "中非共和国"),
    ("cg", "刚果（布）"),
    ("ch", "瑞士"),
    ("ci", "科特迪瓦"),
    ("ck", "库克群岛"),
    ("cl", "智利"),
    ("cm", "喀麦隆"),
    ("cn", "中国"),
    ("co", "哥伦比亚"),
    ("cr", "哥斯达黎加"),
    ("cu", "古巴"),
    ("cv", "佛得角"),
    ("cw", "库拉索"),
    ("cx", "圣诞岛"),
    ("cy", "塞浦路斯"),
    ("cz", "捷克"),
    ("de", "德国"),
    ("dj", "吉布提"),
    ("dk", "丹麦"),
    ("dm", "多米尼克"),
    ("do", "多米尼加共和国"),
    ("dz", "阿尔及利亚"),
    ("ec", "厄瓜多尔"),
    ("ee", "爱沙尼亚"),
    ("eg", "埃及"),
    ("eh", "西撒哈拉"),
    ("er", "厄立特里亚"),
    ("es", "西班牙"),
    ("et", "埃塞俄比亚"),
    ("fi", "芬兰"),
    ("fj", "斐济"),
    ("fk", "福克兰群岛"),
    ("fm", "密克罗尼西亚"),
    ("fo", "法罗群岛"),
    ("fr", "法国"),
    ("ga", "加蓬"),
    ("gb", "英国"),
    ("gd", "格林纳达"),
    ("ge", "格鲁吉亚"),
    ("gf", "法属圭亚那"),
    ("gg", "根西岛"),
    ("gh", "加纳"),
    ("gi", "直布罗陀"),
    ("gl", "格陵兰"),
    ("gm", "冈比亚"),
    ("gn", "几内亚"),
    ("gp", "瓜德罗普"),
    ("gq", "赤道几内亚"),
    ("gr", "希腊"),
    ("gs", "南乔治亚和南桑威奇群岛"),
    ("gt", "危地马拉"),
    ("gu", "关岛"),
    ("gw", "几内亚比绍"),
    ("gy", "圭亚那"),
    ("hk", "香港"),
    ("hm", "赫德岛和麦克唐纳群岛"),
    ("hn", "洪都拉斯"),
    ("hr", "克罗地亚"),
    ("ht", "海地"),
    ("hu", "匈牙利"),
    ("id", "印度尼西亚"),
    ("ie", "爱尔兰"),
    ("il", "以色列"),
    ("im", "马恩岛"),
    ("in", "印度"),
    ("io", "英属印度洋领地"),
    ("iq", "伊拉克"),
    ("ir", "伊朗"),
    ("is", "冰岛"),
    ("it", "意大利"),
    ("je", "泽西岛"),
    ("jm", "牙买加"),
    ("jo", "约旦"),
    ("jp", "日本"),
    ("ke", "肯尼亚"),
    ("kg", "吉尔吉斯斯坦"),
    ("kh", "柬埔寨"),
    ("ki", "基里巴斯"),
    ("km", "科摩罗"),
    ("kn", "圣基茨和尼维斯"),
    ("kp", "朝鲜"),
    ("kr", "韩国"),
    ("kw", "科威特"),
    ("ky", "开曼群岛"),
    ("kz", "哈萨克斯坦"),
    ("la", "老挝"),
    ("lb", "黎巴嫩"),
    ("lc", "圣卢西亚"),
    ("li", "列支敦士登"),
    ("lk", "斯里兰卡"),
    ("lr", "利比里亚"),
    ("ls", "莱索托"),
    ("lt", "立陶宛"),
    ("lu", "卢森堡"),
    ("lv", "拉脱维亚"),
    ("ly", "利比亚"),
    ("ma", "摩洛哥"),
    ("mc", "摩纳哥"),
    ("md", "摩尔多瓦"),
    ("me", "黑山"),
    ("mf", "法属圣马丁"),
    ("mg", "马达加斯加"),
    ("mh", "马绍尔群岛"),
    ("mk", "北马其顿"),
    ("ml", "马里"),
    ("mm", "缅甸"),
    ("mn", "蒙古"),
    ("mo", "澳门"),
    ("mp", "北马里亚纳群岛"),
    ("mq", "马提尼克"),
    ("mr", "毛里塔尼亚"),
    ("ms", "蒙特塞拉特"),
    ("mt", "马耳他"),
    ("mu", "毛里求斯"),
    ("mv", "马尔代夫"),
    ("mw", "马拉维"),
    ("mx", "墨西哥"),
    ("my", "马来西亚"),
    ("mz", "莫桑比克"),
    ("na", "纳米比亚"),
    ("nc", "新喀里多尼亚"),
    ("ne", "尼日尔"),
    ("nf", "诺福克岛"),
    ("ng", "尼日利亚"),
    ("ni", "尼加拉瓜"),
    ("nl", "荷兰"),
    ("no", "挪威"),
    ("np", "尼泊尔"),
    ("nr", "瑙鲁"),
    ("nu", "纽埃"),
    ("nz", "新西兰"),
    ("om", "阿曼"),
    ("pa", "巴拿马"),
    ("pe", "秘鲁"),
    ("pf", "法属波利尼西亚"),
    ("pg", "巴布亚新几内亚"),
    ("ph", "菲律宾"),
    ("pk", "巴基斯坦"),
    ("pl", "波兰"),
    ("pm", "圣皮埃尔和密克隆群岛"),
    ("pn", "皮特凯恩群岛"),
    ("pr", "波多黎各"),
    ("ps", "巴勒斯坦"),
    ("pt", "葡萄牙"),
    ("pw", "帕劳"),
    ("py", "巴拉圭"),
    ("qa", "卡塔尔"),
    ("re", "留尼汪"),
    ("ro", "罗马尼亚"),
    ("rs", "塞尔维亚"),
    ("ru", "俄罗斯"),
    ("rw", "卢旺达"),
    ("sa", "沙特阿拉伯"),
    ("sb", "所罗门群岛"),
    ("sc", "塞舌尔"),
    ("sd", "苏丹"),
    ("se", "瑞典"),
    ("sg", "新加坡"),
    ("sh", "圣赫勒拿"),
    ("si", "斯洛文尼亚"),
    ("sj", "斯瓦尔巴和扬马延"),
    ("sk", "斯洛伐克"),
    ("sl", "塞拉利昂"),
    ("sm", "圣马力诺"),
    ("sn", "塞内加尔"),
    ("so", "索马里"),
    ("sr", "苏里南"),
    ("ss", "南苏丹"),
    ("st", "圣多美和普林西比"),
    ("sv", "萨尔瓦多"),
    ("sx", "荷属圣马丁"),
    ("sy", "叙利亚"),
    ("sz", "斯威士兰"),
    ("tc", "特克斯和凯科斯群岛"),
    ("td", "乍得"),
    ("tf", "法属南部领地"),
    ("tg", "多哥"),
    ("th", "泰国"),
    ("tj", "塔吉克斯坦"),
    ("tk", "托克劳"),
    ("tl", "东帝汶"),
    ("tm", "土库曼斯坦"),
    ("tn", "突尼斯"),
    ("to", "汤加"),
    ("tr", "土耳其"),
    ("tt", "特立尼达和多巴哥"),
    ("tv", "图瓦卢"),
    ("tw", "台湾"),
    ("tz", "坦桑尼亚"),
    ("ua", "乌克兰"),
    ("ug", "乌干达"),
    ("um", "美国本土外小岛屿"),
    ("us", "美国"),
    ("uy", "乌拉圭"),
    ("uz", "乌兹别克斯坦"),
    ("va", "梵蒂冈"),
    ("vc", "圣文森特和格林纳丁斯"),
    ("ve", "委内瑞拉"),
    ("vg", "英属维尔京群岛"),
    ("vi", "美属维尔京群岛"),
    ("vn", "越南"),
    ("vu", "瓦努阿图"),
    ("wf", "瓦利斯和富图纳"),
    ("ws", "萨摩亚"),
    ("ye", "也门"),
    ("yt", "马约特"),
    ("za", "南非"),
    ("zm", "赞比亚"),
    ("zw", "津巴布韦"),
];

/// Two ASCII letters in either case, lower-cased.
fn normalize(code: &str) -> Option<String> {
    let code = code.trim();
    (code.len() == 2 && code.bytes().all(|b| b.is_ascii_alphabetic()))
        .then(|| code.to_ascii_lowercase())
}

fn find(table: &'static [(&'static str, &'static str)], key: &str) -> Option<&'static str> {
    table
        .binary_search_by(|(k, _)| (*k).cmp(key))
        .ok()
        .map(|i| table[i].1)
}

pub fn name_zh(code: &str) -> Option<&'static str> {
    find(NAMES, &normalize(code)?)
}

pub fn svg(code: &str) -> Option<&'static str> {
    let code = normalize(code)?;
    let code = find(SAME_FLAG, &code).unwrap_or(code.as_str());
    find(FLAGS, code)
}

/// The flag at `SIDE`; drawing it takes resvg a few milliseconds, so call it off the UI thread.
pub fn flag(code: &str) -> Option<Pixels> {
    static CACHE: OnceLock<Mutex<HashMap<String, Option<Pixels>>>> = OnceLock::new();
    let key = normalize(code)?;
    let cache = CACHE.get_or_init(Default::default);
    if let Some(found) = cache.lock().unwrap().get(&key) {
        return found.clone();
    }
    let drawn = svg(&key).and_then(|s| crate::net_images::render_svg(s.as_bytes(), SIDE));
    cache.lock().unwrap().insert(key, drawn.clone());
    drawn
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_are_sorted_for_binary_search() {
        for table in [FLAGS, SAME_FLAG, NAMES] {
            assert!(table.windows(2).all(|w| w[0].0 < w[1].0));
        }
    }

    #[test]
    fn every_country_has_a_flag_and_a_name() {
        assert_eq!(NAMES.len(), 249);
        for (code, name) in NAMES {
            assert!(svg(code).is_some(), "{code}");
            assert!(!name.is_empty(), "{code}");
        }
        for (code, _) in FLAGS.iter().chain(SAME_FLAG) {
            assert!(name_zh(code).is_some(), "{code}");
        }
    }

    #[test]
    fn names_follow_cldr_zh() {
        assert_eq!(name_zh("JP"), Some("日本"));
        assert_eq!(name_zh("us"), Some("美国"));
        assert_eq!(name_zh(" SG "), Some("新加坡"));
        assert_eq!(name_zh("HK"), Some("香港"));
        assert_eq!(name_zh("MO"), Some("澳门"));
        assert_eq!(name_zh("TW"), Some("台湾"));
        assert_eq!(name_zh("GB"), Some("英国"));
        assert_eq!(name_zh("DE"), Some("德国"));
    }

    #[test]
    fn codes_outside_iso_have_neither() {
        for code in ["", "J", "JPN", "EU", "XK", "UN", "1a", "日本"] {
            assert_eq!(name_zh(code), None, "{code}");
            assert_eq!(svg(code), None, "{code}");
            assert!(flag(code).is_none(), "{code}");
        }
    }

    #[test]
    fn shared_flags_draw_the_owner_flag() {
        assert_eq!(svg("UM"), svg("us"));
        assert_eq!(svg("sj"), svg("no"));
        assert_eq!(svg("bv"), svg("no"));
        assert_eq!(svg("hm"), svg("au"));
    }

    #[test]
    fn a_flag_is_drawn_round_at_its_side() {
        let jp = flag("jp").unwrap();
        assert_eq!((jp.width(), jp.height()), (SIDE, SIDE));
        let px = jp.as_slice();
        let at = |x: u32, y: u32| px[(y * SIDE + x) as usize];
        assert_eq!(at(0, 0).a, 0);
        let centre = at(SIDE / 2, SIDE / 2);
        assert!(
            centre.a == 255 && centre.r > 200 && centre.g < 60,
            "{centre:?}"
        );
        let field = at(SIDE / 2, 4);
        assert!(
            field.a == 255 && field.r > 220 && field.g > 220,
            "{field:?}"
        );
        assert!(flag("JP").is_some());
    }
}
