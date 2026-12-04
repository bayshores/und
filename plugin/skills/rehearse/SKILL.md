---
name: rehearse
description: Quiz the user about their own project so they can explain it to other people. Every question and answer comes from links the scan proved in the code, with no AI guessing. Use when the user wants to practice, prepare for a demo, interview or code review, or says they cannot explain their own project.
argument-hint: [how many questions, default 5]
---

# Rehearse your own project

1. Run `und rehearse --json --count <n>` (5 without a number from the user). No AI is used. Each question has `prompt`, `choices`, `answer` (the position of the right choice, counted from 0) and `explanation`.
2. Ask the questions one at a time. Show the prompt and the choices as a) b) c) d). Do not show the answer or the explanation before the user has answered.
3. After each answer say whether it is right, then give the `explanation` word for word. It names the file and the line that prove the answer, so the user can look.
4. At the end give the score, and for each wrong answer name the file to read again.

Do not make up questions of your own and do not change an answer: the command only asks what the code proves. If the user says an answer is wrong, show them the line the explanation names.

To rehearse on the map instead, tell the user to open the project in the und desktop app and choose the **Quiz** tab.
