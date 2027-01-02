       IDENTIFICATION DIVISION.
       PROGRAM-ID. BENCHSTRINGS.
      * Cobol Bench STRINGS, stacked WHEN and byte/alias preservation.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 K        PIC 9 VALUE 0.
       01 HITS     PIC 9 VALUE 0.
       01 N        PIC 9(6) VALUE 21208.
       01 OUT-S    PIC X(20) VALUE ALL "!".
       01 SOURCE-S PIC X(8) VALUE "AB,CD   ".
       01 ALIAS-S  REDEFINES SOURCE-S PIC X(8).
       01 FIELD-A  PIC X(3) VALUE SPACES.
       01 FIELD-B  PIC X(3) VALUE SPACES.
       01 HEX-TEXT PIC X(3) VALUE X'80412C'.
       01 HEX-OUT  PIC X(3) VALUE SPACES.
       PROCEDURE DIVISION.
       MAIN-PARA.
           PERFORM VARYING K FROM 1 BY 1 UNTIL K > 3
               EVALUATE K
                   WHEN 1
                   WHEN 2
                       ADD 1 TO HITS
                   WHEN OTHER
                       CONTINUE
               END-EVALUATE
           END-PERFORM
           DISPLAY "HITS " HITS
           STRING "ACCT" DELIMITED BY SIZE
                  N DELIMITED BY SIZE INTO OUT-S
           DISPLAY "[" OUT-S "]"
           UNSTRING SOURCE-S DELIMITED BY ","
               INTO FIELD-A FIELD-B
           DISPLAY "[" FIELD-A "][" FIELD-B "]"
           INSPECT ALIAS-S REPLACING ALL "," BY ";"
           DISPLAY "[" SOURCE-S "]"
           STRING HEX-TEXT DELIMITED BY SIZE INTO HEX-OUT
           IF HEX-OUT = HEX-TEXT
               DISPLAY "HIGH BYTE OK"
           END-IF
           STOP RUN.
