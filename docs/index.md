# legacy-c-metrics

`#if`とマクロの多いCコードを調べ、**どこから直すか、変えると何に響くか、前より悪くなっていないか**を答えるコマンド`lcm`の文書です。

- [分析ギャラリー](https://tya5.github.io/legacy-c-metrics/gallery/): 公開プロジェクトを調べて、人に見せる形にした例。初めての方はここから（[説明](https://github.com/tya5/legacy-c-metrics/blob/main/docs/gallery/README.md)）
- [困りごとから選ぶガイド](guides/README.md): グローバル変数を減らす、変更の影響を調べる、悪化をCIで止める、など
- [利用の手引き](user-guide.md): 入れ方、使い方、困ったとき
- [Betaflightの実例](case-study-betaflight.md): 公開ファームウェアを実際に解析した記録

入手とソースは[GitHubのリポジトリ](https://github.com/tya5/legacy-c-metrics/)にあります。
