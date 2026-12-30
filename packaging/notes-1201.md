## Automatic quality selection

- Each sampled scene must meet the preset SSIM threshold. Optimal targets 0.975.
- A failed first sample skips the second. Switching presets reuses individual measurements.
- The encoder receives a tested CQ directly. The search can stop one step on the conservative side. Manual CQ, custom metrics and target size are unchanged.

## Автоподбор качества

- Каждая проверенная сцена должна пройти порог SSIM. Для «Оптимального» он равен 0,975.
- При неудачной первой пробе вторая пропускается. При смене пресета программа повторно использует измерения отдельных сцен.
- Применяется проверенный CQ без процентной поправки. Поиск может остановиться на один шаг в сторону лучшего качества. Ручной CQ, свои пороги метрик и подбор под размер работают как раньше.
