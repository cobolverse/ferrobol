       IDENTIFICATION DIVISION.
       PROGRAM-ID. T4.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       05 HOURS        PIC 9(3)V99 VALUE 37.50.
       05 RATE         PIC 9(3)V99 VALUE 25.00.
       05 GROSS        PIC 9(5)V99.
       05 NET          PIC 9(5)V99.
       05 FICA-RATE    PIC 9V99 VALUE 0.05.
       05 FICA         PIC 9(5)V99.
       05 QTY          PIC 9(3)V99 VALUE 12.
       05 PRICE        PIC 9(3)V99 VALUE 3.50.
       05 TOTAL        PIC 9(5)V99.
       05 I            PIC 99 VALUE 0.
       05 SUM5         PIC 9(4)V99 VALUE 0.
       05 N            PIC 99 VALUE 5.
       88 IS-POS       VALUE 1 THRU 99.
       88 IS-BIG       VALUE 3 THRU 99.
       88 IS-ZERO      VALUE 0.
       05 GRADE        PIC X(10) VALUE "A".
       05 MSG          PIC X(20).
       05 W1           PIC X(5).
       05 W2           PIC X(5).
       05 W3           PIC X(5).
       05 CNT          PIC 99 VALUE 0.
       05 TXT          PIC X(20) VALUE "a,b,,c,".
       05 SRC          PIC X(20) VALUE "HELLO   WORLD  ".
       05 DST1         PIC X(6).
       05 DST2         PIC X(8).
       05 TALLY1       PIC 99 VALUE 0.
       05 S1           PIC X(10) VALUE "  MISSISSIPPI  ".
       PROCEDURE DIVISION.
       MAIN.
           COMPUTE GROSS = HOURS * RATE.
           DISPLAY "GROSS = " GROSS.
           MULTIPLY GROSS BY FICA-RATE GIVING FICA.
           DISPLAY "FICA  = " FICA.
           DIVIDE GROSS BY 8 GIVING NET.
           DISPLAY "NET/8 = " NET.
           MULTIPLY QTY INTO PRICE GIVING TOTAL.
           DISPLAY "TOTAL = " TOTAL.
           PERFORM INIT-LOOP THRU INIT-EXIT.
           EVALUATE TRUE
               WHEN IS-POS AND IS-BIG
                   DISPLAY "EVAL: pos and big"
               WHEN OTHER
                   DISPLAY "EVAL: other"
           END-EVALUATE.
           EVALUATE GRADE
               WHEN "A"
                   DISPLAY "EVAL GRADE: A"
               WHEN "B", "C"
                   DISPLAY "EVAL GRADE: B/C"
               WHEN OTHER
                   DISPLAY "EVAL GRADE: other"
           END-EVALUATE.
           IF IS-BIG
               DISPLAY "IF cond-name: big"
           END-IF.
           IF NOT IS-ZERO
               DISPLAY "IF NOT cond-name: not zero"
           END-IF.
           STRING "X=" DELIMITED BY SIZE N DELIMITED BY SPACE
                  " ok" DELIMITED BY SIZE INTO MSG.
           DISPLAY MSG.
           UNSTRING TXT DELIMITED BY "," INTO W1 W2 W3
               TALLYING IN CNT.
           DISPLAY "UNSTRING: [" W1 "][" W2 "][" W3 "] cnt=" CNT.
           INSPECT S1 TALLYING TALLY1 FOR ALL "S".
           DISPLAY "INSPECT SS count = " TALLY1.
           INSPECT SRC REPLACING ALL "O" BY "0".
           DISPLAY "INSPECT repl = " SRC.
           STOP RUN.
       INIT-LOOP.
           ADD 1 TO I.
           IF I GREATER THAN 3
               GO TO INIT-EXIT.
           COMPUTE SUM5 = SUM5 + I.
           GO TO INIT-LOOP.
       INIT-EXIT.
           DISPLAY "SUM 1..3 = " SUM5.
