       IDENTIFICATION DIVISION.
       PROGRAM-ID. PERFVARY.
      * PERFORM forms from cobolverse/ferrobol#6: inline PERFORM VARYING
      * (negative BY, AFTER, EXIT PERFORM CYCLE, a table subscript) and
      * an out-of-line PERFORM with UNTIL, TIMES or VARYING.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 I        PIC 99.
       01 J        PIC 99.
       01 K        PIC 99 VALUE 0.
       01 A        PIC 9(2) VALUE 5.
       01 TOTAL    PIC 9(4) VALUE 0.
       01 TBL.
           05 T    PIC 99 OCCURS 4.
       PROCEDURE DIVISION.
       MAIN-PARA.
           PERFORM VARYING I FROM 3 BY -1 UNTIL I < 1
               DISPLAY "DOWN " I
           END-PERFORM
           PERFORM VARYING I FROM 1 BY 2 UNTIL I > 7
               DISPLAY "ODD " I
           END-PERFORM
           PERFORM VARYING I FROM 1 BY 1 UNTIL I > 2
                   AFTER J FROM 1 BY 1 UNTIL J > 3
               DISPLAY "IJ " I J
           END-PERFORM
           PERFORM VARYING I FROM 1 BY 1 UNTIL I > 5
               IF I = 3
                   EXIT PERFORM CYCLE
               END-IF
               DISPLAY "CYC " I
           END-PERFORM
           PERFORM VARYING I FROM 1 BY 1 UNTIL I > 4
               COMPUTE T(I) = I * 10
           END-PERFORM
           DISPLAY "T " T(1) T(2) T(3) T(4)
           PERFORM STEP-UP UNTIL K > 3
           DISPLAY "K " K
           PERFORM ADD-I 3 TIMES
           DISPLAY "TOTAL " TOTAL
           MOVE 0 TO TOTAL
           PERFORM ADD-I VARYING I FROM 1 BY 1 UNTIL I > 4
           DISPLAY "SUM " TOTAL
           STOP RUN.
       STEP-UP.
           ADD A TO K.
       ADD-I.
           ADD I TO TOTAL.
