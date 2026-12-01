Each number is the middle value (median) of the runs, except the right answers (a count) and the price (a mean).

### All tasks

| Setup | Right answers | Tool calls | Of them und's | Tokens | Tokens written | Price per run | Time |
|---|---|---|---|---|---|---|---|
| search | 24 of 24 | 1 | 0 | 13,350 | 470 | $0.017 | 5 s |
| und | 24 of 24 | 2 | 0.5 | 23,169 | 470 | $0.016 | 4 s |
| und+list | 24 of 24 | 1 | 0 | 20,746 | 475 | $0.021 | 5 s |

### nest (1,605 code files)

| Setup | Right answers | Tool calls | Of them und's | Tokens | Tokens written | Price per run | Time |
|---|---|---|---|---|---|---|---|
| search | 12 of 12 | 1 | 0 | 12,632 | 374 | $0.010 | 4 s |
| und | 12 of 12 | 2 | 0 | 15,946 | 446 | $0.011 | 4 s |
| und+list | 12 of 12 | 1 | 0 | 19,972 | 398 | $0.016 | 4 s |

### und (135 code files)

| Setup | Right answers | Tool calls | Of them und's | Tokens | Tokens written | Price per run | Time |
|---|---|---|---|---|---|---|---|
| search | 12 of 12 | 2.5 | 0 | 23,538 | 872 | $0.024 | 8 s |
| und | 12 of 12 | 2 | 1 | 26,272 | 560 | $0.020 | 5 s |
| und+list | 12 of 12 | 2 | 0 | 31,772 | 656 | $0.026 | 5 s |

### Each task

| Task | Kind | search | und | und+list |
|---|---|---|---|---|
| und-callers | what calls a function | 2/2 right, 2.5 calls, 19,837 tokens | 2/2 right, 1.5 calls, 19,546 tokens | 2/2 right, 1 calls, 20,746 tokens |
| und-impact | what a change affects | 2/2 right, 2 calls, 18,650 tokens | 2/2 right, 3 calls, 24,409 tokens | 2/2 right, 2.5 calls, 28,756 tokens |
| und-string | where a string is | 2/2 right, 1 calls, 11,970 tokens | 2/2 right, 1 calls, 15,005 tokens | 2/2 right, 1 calls, 19,986 tokens |
| und-several-files | a change across several files | 2/2 right, 2 calls, 24,084 tokens | 2/2 right, 3 calls, 32,786 tokens | 2/2 right, 3 calls, 42,503 tokens |
| und-find | find code from a description | 2/2 right, 4 calls, 32,602 tokens | 2/2 right, 2 calls, 28,532 tokens | 2/2 right, 2.5 calls, 31,772 tokens |
| und-who-computes | what calls a function | 2/2 right, 7.5 calls, 69,639 tokens | 2/2 right, 2.5 calls, 33,730 tokens | 2/2 right, 3.5 calls, 49,053 tokens |
| nest-callers | what calls a function | 2/2 right, 1 calls, 12,973 tokens | 2/2 right, 1 calls, 15,476 tokens | 2/2 right, 1 calls, 20,010 tokens |
| nest-callers-2 | what calls a function | 2/2 right, 1 calls, 12,476 tokens | 2/2 right, 2 calls, 15,764 tokens | 2/2 right, 1 calls, 19,896 tokens |
| nest-impact | what a change affects | 2/2 right, 1.5 calls, 18,096 tokens | 2/2 right, 2.5 calls, 24,109 tokens | 2/2 right, 2.5 calls, 32,288 tokens |
| nest-string | where a string is | 2/2 right, 1 calls, 12,014 tokens | 2/2 right, 2 calls, 23,169 tokens | 2/2 right, 1 calls, 19,778 tokens |
| nest-several-files | a change across several files | 2/2 right, 1.5 calls, 12,845 tokens | 2/2 right, 2 calls, 15,960 tokens | 2/2 right, 1.5 calls, 20,688 tokens |
| nest-find | find code from a description | 2/2 right, 1 calls, 12,382 tokens | 2/2 right, 1 calls, 15,460 tokens | 2/2 right, 1 calls, 19,940 tokens |
