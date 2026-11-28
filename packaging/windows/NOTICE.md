# Windows 安装包来源

安装包由 Inno Setup 构建。编译器不随应用源码或安装目录分发；生成的安装／卸载程序使用 Inno Setup 的引导程序。

- 上游：[jrsoftware/issrc](https://github.com/jrsoftware/issrc)，本轮使用 6.6.1。
- [Inno Setup 许可](INNO-SETUP-LICENSE.txt)，保留 Jordan Russell 与 Martijn Laan 的版权声明；原文来自上游 `is-6_6_1/license.txt`。
- 简体中文向导文本：[上游翻译](https://github.com/jrsoftware/issrc/blob/is-6_6_1/Files/Languages/Unofficial/ChineseSimplified.isl)，保留译者声明于 `languages/ChineseSimplified.isl`。
- 应用 ICO 和 PNG 为维护者提供的 NieoLand 标识，原文件复制到 `assets/nieoland.ico` 与 `assets/nieoland.png`，未修改图案。

安装包不包含个人配置、邮件、词库、语音模型或本地验收材料。默认单用户安装，数据存于应用目录的 `data`；卸载可选择保留或删除。安装包目前未附代码签名证书。
